//! Sets a page in two languages.
//!
//! A page is rows: a paragraph, or part of a long one, with the same words in
//! the other language beside it or under it. Every row starts level on both
//! sides, so the eye that crosses over lands in the right place. A page ends
//! between two sentences that face each other, unless that would leave a large
//! part of it empty. Then the sentence goes on overleaf, on both sides at once.
//!
//! Pages are not counted ahead. A novel is hundreds of them, and measuring
//! them all before the first is shown would leave the owner in front of an
//! empty panel at every change of size. A page is filled from the place it
//! starts at, and the page before is found by filling backwards.

use crate::book::Book;
use kobo_sdk::prelude::*;
use kobo_sdk::{BandAlign, ParagraphPresentation, RichTextSpan, SlotWidth, TextPresentation};
use kobo_ui::{Chrome, DisplayMetrics, Face, FontSize, Orientation, Space};
use std::ops::Range;

/// The action a hold on a word sends.
pub const HOLD: &str = "translate";

/// Stands for a chapter's name where a pair would be.
pub const NAME: usize = usize::MAX;

/// The strip of paper between the two columns, in tenths of a millimetre. A
/// band puts its own small gap on either side of it.
const GUTTER: u16 = 10;

/// The part of a page that may stay empty at its foot before a sentence is
/// carried over instead: one part in this many.
const EMPTY: i32 = 6;

/// How the two languages share the page.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Layout {
    /// Two columns, with the reader on its side.
    Beside,
    /// Each paragraph with the other language under it, set in from the edge.
    #[default]
    Under,
    /// One language fills the page, and one tap puts the other in its place.
    Alone,
}

impl Layout {
    pub const ALL: [Self; 3] = [Self::Beside, Self::Under, Self::Alone];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Beside => "beside",
            Self::Under => "under",
            Self::Alone => "alone",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Beside => "Side by side",
            Self::Under => "Stacked",
            Self::Alone => "One at a time",
        }
    }

    pub const fn orientation(self) -> Orientation {
        match self {
            Self::Beside => Orientation::Landscape,
            Self::Under | Self::Alone => Orientation::Portrait,
        }
    }

    /// The most letters run together in one row. A paragraph longer than this
    /// is set as several rows, or the two languages drift apart inside it.
    const fn longest(self) -> usize {
        match self {
            Self::Beside => 600,
            Self::Under => 420,
            Self::Alone => 1_200,
        }
    }
}

/// Where a page starts: at a pair, or part of the way through one that began
/// on the page before.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub struct Place {
    pub pair: usize,
    /// How many lines of the pair are on earlier pages.
    pub line: usize,
}

impl Place {
    pub const fn at(pair: usize) -> Self {
        Self { pair, line: 0 }
    }
}

/// The words of one language in one row.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Words {
    pub text: String,
    pub spans: Vec<RichTextSpan>,
    pub shape: ParagraphPresentation,
    /// Which pair each stretch of `text` is from.
    pairs: Vec<(usize, usize)>,
}

impl Words {
    /// One sentence by itself.
    pub fn of(source: &str) -> Self {
        let mut words = Self::default();
        words.append(source, 0, TextPresentation::default());
        words
    }

    /// The start of the words, with a mark where they were cut.
    pub fn clipped(&self, most: usize) -> Self {
        match self.text.char_indices().nth(most) {
            Some((end, _)) => {
                let mut words = self.cut(0, end);
                words.text.push('…');
                words
            }
            None => self.clone(),
        }
    }

    /// Appends one sentence, turning its marks into type.
    fn append(&mut self, source: &str, pair: usize, look: TextPresentation) {
        // An underscore with no partner is one the writer typed.
        let marked = source.matches('_').count() % 2 == 0;
        let mut leaning = false;
        if !self.text.is_empty() {
            self.text.push(' ');
        }
        self.pairs.push((self.text.len(), pair));
        let mut run = self.text.len();
        for character in source.chars() {
            match character {
                '_' if marked => {
                    self.close(run, look, leaning);
                    run = self.text.len();
                    leaning = !leaning;
                }
                '¶' | '¦' => {
                    self.close(run, look, leaning);
                    self.text.truncate(self.text.trim_end().len());
                    if !self.text.is_empty() {
                        self.text.push('\n');
                    }
                    run = self.text.len();
                }
                ' ' if self.text.is_empty() || self.text.ends_with('\n') => {}
                _ => self.text.push(character),
            }
        }
        self.close(run, look, leaning);
    }

    fn close(&mut self, start: usize, look: TextPresentation, leaning: bool) {
        let presentation = TextPresentation {
            emphasis: look.emphasis || leaning,
            ..look
        };
        let end = self.text.trim_end().len();
        if start < end && presentation != TextPresentation::default() {
            self.spans.push(RichTextSpan {
                start,
                end,
                presentation,
            });
        }
    }

    /// The pair that a byte of the set text belongs to.
    pub fn pair_at(&self, offset: usize) -> Option<usize> {
        let place = self.pairs.partition_point(|(from, _)| *from <= offset);
        self.pairs
            .get(place.saturating_sub(1))
            .map(|(_, pair)| *pair)
    }

    /// The stretch between two bytes, for a sentence that runs over a page.
    fn cut(&self, from: usize, to: usize) -> Self {
        let text = self.text.get(from..to).unwrap_or_default().to_owned();
        Self {
            spans: self
                .spans
                .iter()
                .filter(|span| span.end > from && span.start < to)
                .map(|span| RichTextSpan {
                    start: span.start.max(from) - from,
                    end: span.end.min(to) - from,
                    presentation: span.presentation,
                })
                .collect(),
            shape: self.shape,
            pairs: self
                .pair_at(from)
                .map(|pair| (0, pair))
                .into_iter()
                .collect(),
            text,
        }
    }
}

/// The same words in both languages. The first is the one on the left, or on
/// top, or the one that is shown.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Row {
    pub sides: [Words; 2],
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Page {
    pub layout: Layout,
    pub rows: Vec<Row>,
    /// Where the next page starts. None on the last.
    pub next: Option<Place>,
}

impl Page {
    /// Puts the page on a screen.
    pub fn draw(&self, mut screen: ScreenBuilder) -> ScreenBuilder {
        for (number, row) in self.rows.iter().enumerate() {
            let [first, second] = &row.sides;
            screen = match self.layout {
                Layout::Beside => screen.band(
                    BandAlign::Top,
                    [
                        (SlotWidth::Fill, column(Some(first))),
                        (SlotWidth::Fixed(GUTTER), column(None)),
                        (SlotWidth::Fill, column(Some(second))),
                    ],
                ),
                Layout::Under => {
                    let screen = column(Some(first))(screen);
                    column(Some(second))(screen)
                }
                Layout::Alone if first.text.is_empty() => screen,
                Layout::Alone => screen.selectable_rich_text_linking(
                    first.text.as_str(),
                    first.spans.clone(),
                    first.shape,
                    number as u64,
                    0,
                    Vec::<(&str, usize, usize)>::new(),
                ),
            };
        }
        if self.layout == Layout::Alone {
            screen = screen.hold(HOLD);
        }
        screen
    }
}

fn column(words: Option<&Words>) -> impl FnOnce(ScreenBuilder) -> ScreenBuilder + '_ {
    move |slot| match words.filter(|words| !words.text.is_empty()) {
        Some(words) => slot.rich_text(words.text.as_str(), words.spans.clone(), words.shape),
        None => slot,
    }
}

/// A row that has been measured: its words, and the lines each side takes.
struct Set {
    row: Row,
    lines: [Vec<(usize, usize)>; 2],
}

/// Sets pages of one book for one layout and one panel.
pub struct Pager<'a> {
    book: &'a Book,
    layout: Layout,
    /// The languages have changed places.
    swapped: bool,
    /// How wide each language is set.
    width: i32,
    height: i32,
    gap: i32,
    line: i32,
    em: i32,
}

impl<'a> Pager<'a> {
    /// Runs `body` with the type at the size the page is set in, which is
    /// what every measure in here depends on. `metrics` is the panel upright.
    pub fn with<T>(
        book: &'a Book,
        layout: Layout,
        swapped: bool,
        metrics: DisplayMetrics,
        body: impl FnOnce(&Self) -> T,
    ) -> T {
        let metrics = metrics.oriented(layout.orientation());
        kobo_ui::with_text_scale(metrics.text_scale, || {
            kobo_ui::with_reading_scale(metrics.text_scale, || {
                let whole = metrics.book_page_area(true);
                // The button that changes the language takes its own strip.
                let bar = layout == Layout::Alone;
                let area = metrics.prose_area_in(true, bar, Face::Reading);
                let between = 2 * metrics.space(Space::Small) + metrics.tenth_mm(i32::from(GUTTER));
                let width = if layout == Layout::Beside {
                    (whole.width - between) / 2
                } else {
                    whole.width
                };
                body(&Self {
                    book,
                    layout,
                    swapped,
                    width: width.max(1),
                    height: area.height.max(1),
                    gap: area.gap,
                    line: FontSize::Body.line_height_in(Face::Reading).max(1),
                    em: kobo_ui::measure_text_in("M", FontSize::Body, Face::Reading).0,
                })
            })
        })
    }

    /// The pairs of the row that holds `pair`. Worked out from where the
    /// paragraph starts and not from where the page does, so a paragraph is
    /// divided in the same places whichever way it is come to.
    fn row_around(&self, pair: usize) -> Range<usize> {
        let chapter = self.chapter(pair);
        let mut opening = pair;
        while opening > chapter.start && !self.book.opens(opening) {
            opening -= 1;
        }
        let mut start = opening;
        let mut letters = 0;
        for next in opening..chapter.end {
            if next > start && self.book.opens(next) {
                return start..next;
            }
            let length = self.book.length(next);
            if next > start && letters + length > self.layout.longest() {
                if next > pair {
                    return start..next;
                }
                start = next;
                letters = 0;
            }
            letters += length;
        }
        start..chapter.end
    }

    fn chapter(&self, pair: usize) -> Range<usize> {
        self.book
            .chapters
            .get(self.book.chapter_at(pair))
            .map_or(0..self.book.count(), |chapter| chapter.pairs.clone())
    }

    fn shape(&self, side: usize, opens: bool, first: bool) -> ParagraphPresentation {
        let under = self.layout == Layout::Under && side == 1;
        ParagraphPresentation {
            // The space that tells a new paragraph from a row that carries
            // the last one on. Stacked, every row needs some, or the line
            // above seems to belong to the row below.
            margin_before_em: match (opens, self.layout) {
                _ if first || under => 0,
                (true, _) => 45,
                (false, Layout::Under) => 25,
                (false, _) => 0,
            },
            start_indent_em: if under { 150 } else { 0 },
            ..ParagraphPresentation::PLAIN
        }
    }

    /// Sets a run of pairs as one row.
    fn row(&self, pairs: Range<usize>, first: bool) -> Set {
        let opens = self.book.opens(pairs.start);
        let mut row = Row::default();
        for (place, words) in row.sides.iter_mut().enumerate() {
            let side = self.side(place);
            for pair in pairs.clone() {
                let source = self.book.words(pair, side);
                if !source.is_empty() {
                    words.append(source, pair, TextPresentation::default());
                }
            }
            if words.text.is_empty() && self.layout == Layout::Alone {
                // Nothing at all would look like a page that failed to load.
                let look = TextPresentation {
                    emphasis: true,
                    ..TextPresentation::default()
                };
                words.append("This passage is not in this edition.", pairs.start, look);
            }
            words.shape = self.shape(place, opens, first);
        }
        self.measured(row)
    }

    /// One pair by itself, for the ones that go on over the page.
    fn sentence(&self, pair: usize, first: bool) -> Set {
        let alone = Range {
            start: pair,
            end: pair + 1,
        };
        self.row(alone, first)
    }

    /// The names of a chapter, in bold above its first row.
    fn title(&self, chapter: usize) -> Option<Set> {
        let titles = &self.book.chapters.get(chapter)?.titles;
        if titles.iter().all(String::is_empty) {
            return None;
        }
        let strong = TextPresentation {
            strong: true,
            ..TextPresentation::default()
        };
        let mut row = Row::default();
        for (place, words) in row.sides.iter_mut().enumerate() {
            let title = &titles[self.side(place)];
            if !title.is_empty() {
                words.append(title, NAME, strong);
            }
            // Stacked, the space goes under the pair of them.
            let more =
                self.layout == Layout::Under && place == 0 && !titles[self.side(1)].is_empty();
            words.shape = ParagraphPresentation {
                margin_after_em: if more { 0 } else { 60 },
                ..self.shape(place, false, true)
            };
        }
        let mut set = self.measured(row);
        // Some titles are a sentence long. In full they can fill the page at
        // the largest type, so there they stop half way down it. The list of
        // chapters has them whole.
        let most = usize::try_from(self.height / 2 / self.line).unwrap_or(0);
        let most = if self.layout == Layout::Under {
            most / 2
        } else {
            most
        };
        for (words, lines) in set.row.sides.iter_mut().zip(&mut set.lines) {
            if lines.len() > most.max(1) {
                lines.truncate(most.max(1));
                let end = lines.last().map_or(0, |(_, end)| *end);
                // Room for the mark that says there is more.
                let shorter = words.text[..end]
                    .char_indices()
                    .rev()
                    .nth(3)
                    .map_or(0, |(at, _)| at);
                *words = words.cut(0, shorter);
                words.text.truncate(words.text.trim_end().len());
                words.text.push('…');
                for span in &mut words.spans {
                    span.end = words.text.len();
                }
            }
        }
        Some(set)
    }

    /// Which language of the file stands in a place on the page.
    fn side(&self, place: usize) -> usize {
        if self.swapped {
            1 - place
        } else {
            place
        }
    }

    fn measured(&self, row: Row) -> Set {
        let lines = [self.lines(&row.sides[0]), self.lines(&row.sides[1])];
        Set { row, lines }
    }

    /// The first and last byte of each line these words are set on.
    fn lines(&self, words: &Words) -> Vec<(usize, usize)> {
        if words.text.is_empty() {
            return Vec::new();
        }
        let indent = self.em * i32::from(words.shape.start_indent_em) / 100;
        let mut cursor = 0;
        kobo_ui::wrap_rich_text(
            &words.text,
            &words.spans,
            (self.width - indent).max(1),
            FontSize::Body,
            Face::Reading,
            &[],
            self.line,
        )
        .into_iter()
        .map_while(|line| {
            let start = cursor + words.text[cursor..].find(&line)?;
            cursor = start + line.len();
            Some((start, cursor))
        })
        .collect()
    }

    fn em_of_line(&self, hundredths: u16) -> i32 {
        self.line * i32::from(hundredths) / 100
    }

    /// How much of the page a row takes, without the gap above it.
    fn tall(&self, set: &Set) -> i32 {
        let side = |place: usize| {
            let words = &set.row.sides[place];
            if set.lines[place].is_empty() {
                return 0;
            }
            let lines = i32::try_from(set.lines[place].len()).unwrap_or(i32::MAX / 4096);
            (lines * self.line).max(kobo_ui::MIN_TEXT_HEIGHT)
                + self.em_of_line(words.shape.margin_before_em)
                + self.em_of_line(words.shape.margin_after_em)
        };
        match self.layout {
            Layout::Beside | Layout::Alone => side(0).max(side(1)),
            Layout::Under => {
                let gap = if side(0) > 0 && side(1) > 0 {
                    self.gap
                } else {
                    0
                };
                side(0) + gap + side(1)
            }
        }
    }

    /// The lines of a pair, counted down the page.
    fn count_lines(&self, set: &Set) -> usize {
        let [first, second] = &set.lines;
        match self.layout {
            Layout::Beside | Layout::Alone => first.len().max(second.len()),
            Layout::Under => first.len() + second.len(),
        }
    }

    /// How many lines of a pair a stretch of the page holds.
    fn room(&self, height: i32) -> usize {
        let height = if self.layout == Layout::Under {
            height - self.gap
        } else {
            height
        };
        usize::try_from(height / self.line).unwrap_or(0)
    }

    /// Whether a pair that would fit on a page of its own may go on over the
    /// page after `lines` of its lines, with `left` of the page empty if it
    /// does not.
    ///
    /// Stacked, it may not: the words would be on one page and the same words
    /// in the other language on the next. Otherwise both languages have to
    /// go on, by more than one line, or one column would start empty.
    fn divides(&self, set: &Set, lines: usize, left: i32) -> bool {
        let shorter = set.lines[0].len().min(set.lines[1].len());
        self.layout != Layout::Under
            && left > self.height / EMPTY
            && lines >= 2
            && lines + 2 <= shorter
    }

    fn cut(&self, set: &Set, lines: &Range<usize>) -> Set {
        let mut out = Set {
            row: Row::default(),
            lines: [Vec::new(), Vec::new()],
        };
        let mut passed = 0;
        for (place, all) in set.lines.iter().enumerate() {
            let from = lines.start.saturating_sub(passed).min(all.len());
            let to = lines.end.saturating_sub(passed).min(all.len());
            if self.layout == Layout::Under {
                passed += all.len();
            }
            if from < to {
                let (start, end) = (all[from].0, all[to - 1].1);
                let mut words = set.row.sides[place].cut(start, end);
                if lines.start > 0 {
                    words.shape.margin_before_em = 0;
                }
                out.lines[place] = all[from..to]
                    .iter()
                    .map(|(first, last)| (first - start, last - start))
                    .collect();
                out.row.sides[place] = words;
            }
        }
        if self.layout == Layout::Alone && out.lines[0].is_empty() {
            // The language on the page has finished and the other has not. A
            // blank page would look like one that failed to load.
            let look = TextPresentation {
                emphasis: true,
                ..TextPresentation::default()
            };
            let pair = set.row.sides[0].pair_at(0).unwrap_or(0);
            out.row.sides[0].append("The other language has more of this passage.", pair, look);
            out.lines[0] = self.lines(&out.row.sides[0]);
        }
        out
    }

    /// The height of a chapter's name and the gap under it, when `pair` is
    /// where the chapter starts.
    fn above(&self, pair: usize) -> (i32, Option<Set>) {
        let chapter = self.book.chapter_at(pair);
        let title = self
            .book
            .chapters
            .get(chapter)
            .filter(|found| found.pairs.start == pair)
            .and_then(|_| self.title(chapter));
        let height = title.as_ref().map_or(0, |set| self.tall(set) + self.gap);
        (height, title)
    }

    /// The page that starts at `from`, stopping short of `until` when the
    /// page after it is already known.
    pub fn page(&self, from: Place, until: Option<Place>) -> Page {
        let mut page = Page {
            layout: self.layout,
            ..Page::default()
        };
        let from = self.settle(from);
        let until = until.filter(|until| *until > from);
        let end = self.chapter(from.pair).end;
        // Where a page ends that has shown this many lines of a pair.
        let after = |pair: usize, lines: usize, all: usize| {
            if lines < all {
                Some(Place { pair, line: lines })
            } else {
                (pair + 1 < self.book.count()).then_some(Place::at(pair + 1))
            }
        };
        // The line of a pair that the next page is known to start at.
        let known = |pair: usize| {
            until
                .filter(|until| until.pair == pair && until.line > 0)
                .map(|until| until.line)
        };
        let mut used = 0;
        let mut pair = from.pair;
        // Only a sentence can be longer than the page, and only where the
        // page has nothing else on it but the chapter's name.
        let mut fresh = true;
        if from.line > 0 {
            let set = self.sentence(pair, true);
            let all = self.count_lines(&set);
            let to = (from.line + self.room(self.height).max(1))
                .min(known(pair).unwrap_or(all))
                .min(all);
            let shown = self.cut(&set, &(from.line..to));
            used = self.tall(&shown);
            page.rows.push(shown.row);
            page.next = after(pair, to, all);
            if to < all {
                return page;
            }
            pair += 1;
            fresh = false;
        } else if let (above, Some(title)) = self.above(pair) {
            used = above - self.gap;
            page.rows.push(title.row);
        }
        while pair < end {
            if until.is_some_and(|until| until.pair <= pair && until.line == 0) {
                page.next = until;
                return page;
            }
            let first = page.rows.is_empty();
            let gap = if first { 0 } else { self.gap };
            let left = self.height - used - gap;
            let stop = until.map_or(end, |until| until.pair.max(pair));
            let whole = self.row_around(pair).end.min(stop);
            let fitting = (pair + 1..=whole).rev().find_map(|to| {
                let set = self.row(pair..to, first);
                (self.tall(&set) <= left).then_some((to, set))
            });
            if let Some((to, set)) = fitting {
                used += gap + self.tall(&set);
                page.rows.push(set.row);
                pair = to;
                fresh = false;
                continue;
            }
            let set = self.sentence(pair, first || fresh);
            let all = self.count_lines(&set);
            let margin = self.em_of_line(set.row.sides[0].shape.margin_before_em);
            let room = self.room(left - margin);
            let lines = match known(pair) {
                Some(line) => line.min(room.max(usize::from(fresh))),
                None if fresh => room.max(1),
                None if self.divides(&set, room, left) => room,
                None => 0,
            };
            if lines > 0 {
                let shown = self.cut(&set, &(0..lines.min(all)));
                page.rows.push(shown.row);
            }
            page.next = after(pair, lines, all);
            return page;
        }
        page.next = (end < self.book.count()).then_some(Place::at(end));
        page
    }

    /// Where the page before the one that starts at `from` starts, or `from`
    /// itself at the start of the book.
    pub fn before(&self, from: Place) -> Place {
        let from = self.settle(from);
        let mut used = 0;
        let mut start = from.pair;
        if from.line > 0 {
            let (above, _) = self.above(start);
            let set = self.sentence(start, false);
            if from.line > self.room(self.height - above) {
                return self.ending_at(start, from.line);
            }
            used = self.tall(&self.cut(&set, &(0..from.line)));
        }
        let Some(last) = (start + usize::from(from.line > 0)).checked_sub(1) else {
            return from;
        };
        let chapter = self.chapter(last);
        let (above, _) = self.above(chapter.start);
        while start > chapter.start {
            let row = self.row_around(start - 1);
            let gap = if used == 0 { 0 } else { self.gap };
            let fitting = (row.start..start).find_map(|first| {
                let head = if first == chapter.start { above } else { 0 };
                let tall = gap + self.tall(&self.row(first..start, false));
                (used + tall + head <= self.height).then_some((first, tall))
            });
            let Some((first, tall)) = fitting else {
                break;
            };
            used += tall;
            start = first;
        }
        if start > chapter.start && used > 0 {
            let left = self.height - used - self.gap;
            let set = self.sentence(start - 1, false);
            let hidden = self.count_lines(&set).saturating_sub(self.room(left));
            if self.divides(&set, hidden, left) {
                return Place {
                    pair: start - 1,
                    line: hidden,
                };
            }
        }
        if used > 0 {
            return Place::at(start);
        }
        // The sentence before is longer than a page, so the page before is
        // the last of it.
        let lines = self.count_lines(&self.sentence(last, true));
        self.ending_at(last, lines)
    }

    /// Where a page starts that ends after this many lines of a pair and has
    /// no room for what is before it.
    fn ending_at(&self, pair: usize, lines: usize) -> Place {
        let line = lines.saturating_sub(self.room(self.height).max(1));
        let (above, _) = self.above(pair);
        if above == 0 {
            return Place { pair, line };
        }
        // The lines under the chapter's name are a page already, and one that
        // began among them would show them twice.
        let under = self.room(self.height - above).max(1);
        Place {
            pair,
            line: if under < lines { line.max(under) } else { 0 },
        }
    }

    /// The nearest place there is, for one saved in another layout, at
    /// another size, or in an earlier edition of the book.
    pub fn settle(&self, from: Place) -> Place {
        let pair = from.pair.min(self.book.count().saturating_sub(1));
        if from.line == 0 || pair != from.pair {
            return Place::at(pair);
        }
        let lines = self.count_lines(&self.sentence(pair, true));
        Place {
            pair,
            line: from.line.min(lines.saturating_sub(1)),
        }
    }
}

/// What the reader draws around a screen. A page of a book has no strip with
/// the clock over it, and every other screen does.
pub fn shell(screen: &Screen) -> Chrome {
    Chrome::for_screen(screen, false, Chrome::measuring(true).status)
}

/// Whether a screen has room for everything on it, measured as it is drawn.
pub fn fits(screen: &Screen, metrics: &DisplayMetrics) -> bool {
    kobo_ui::with_text_scale(metrics.text_scale, || {
        kobo_ui::with_reading_scale(metrics.text_scale, || {
            screen
                .diagnostics(metrics, &shell(screen))
                .issues
                .is_empty()
        })
    })
}
