//! The screens, built from the game and nothing else, so each can be measured
//! before it is shown.
use super::art::{entries, finished, Plan, Shelf};
use super::game::{Game, Outcome, Progress, Puzzle, Way};
use super::ink::Place;
use super::sheet::{link, room_on, Link, Sheet};
use kobo_sdk::game::{self as chrome, Menu};
use kobo_sdk::{
    BandAlign, BannerLevel, Chrome, Context, DisplayMetrics, ParagraphAlignment,
    ParagraphPresentation, RichTextSpan, Screen, ScreenBuilder, SlotWidth, Space, TextPresentation,
};
use kobo_ui::{measure_text, one_line, FontSize, LayoutKind};

/// What the line over the letters says until the first word of all has been
/// entered. After that it has nothing to add.
pub const START: &str = "Tap letters to spell a word, then Enter.";
/// The two ways to play, with what a tap on the name of each raises.
pub const WAYS: [(Way, &str); 2] = [(Way::Middle, "way-middle"), (Way::Once, "way-once")];
/// What they are called: their rules, and shorter where a narrow panel at a
/// large text size would cut those off. Both are in the order of [`WAYS`].
pub const NAMES: [[&str; 2]; 2] = [
    ["Use the middle letter", "Use each letter once"],
    ["Middle letter", "Letters once"],
];
/// Where the handles of the pictures are counted from: the words on the
/// playing page, which change only when one goes in, the letters, which change
/// with each tap, and any other page.
const LIST: u32 = 100;
const PLAY: u32 = 200;
const PAGE: u32 = 300;

/// The leading of the word list's own pages, which turn rather than close up.
const LIST_LEADING: u16 = 130;

/// A word as it is printed: found, filled in for the player, or a blank.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    text: String,
    shown: bool,
}

impl Entry {
    fn plain(word: &str) -> Self {
        Self {
            text: word.to_owned(),
            shown: false,
        }
    }
    /// One stroke for each letter. The spaces between them do not break, so a
    /// blank is never split over two lines.
    fn blank(word: &str) -> Self {
        Self {
            text: vec!["_"; word.len()].join("\u{a0}"),
            shown: false,
        }
    }
    fn needed(puzzle: &Puzzle, progress: &Progress, index: usize) -> Self {
        let word = puzzle.needed[index];
        if !progress.has(index) {
            Self::blank(word)
        } else if progress.shown.contains(&index) {
            Self {
                text: word.to_owned(),
                shown: true,
            }
        } else {
            Self::plain(word)
        }
    }
}

/// One column of words. A word the player was shown is set in italics, as a
/// printed answer page tells its own additions from the solver's.
fn column(builder: ScreenBuilder, entries: &[Entry], leading: u16) -> ScreenBuilder {
    let mut text = String::new();
    let mut spans = Vec::new();
    for entry in entries {
        if !text.is_empty() {
            text.push('\n');
        }
        let start = text.len();
        text.push_str(&entry.text);
        if entry.shown {
            spans.push(RichTextSpan {
                start,
                end: text.len(),
                presentation: TextPresentation {
                    emphasis: true,
                    ..TextPresentation::default()
                },
            });
        }
    }
    if text.is_empty() {
        builder
    } else {
        builder.rich_text(
            text,
            spans,
            ParagraphPresentation {
                line_height_percent: leading,
                ..ParagraphPresentation::PLAIN
            },
        )
    }
}

/// Words side by side. A short last column still takes its share of the page,
/// so the columns stand in the same places all the way down.
fn columns(builder: ScreenBuilder, set: Vec<Vec<Entry>>, leading: u16) -> ScreenBuilder {
    if set.iter().all(Vec::is_empty) {
        return builder;
    }
    builder.band(
        BandAlign::Top,
        set.into_iter().map(|entries| {
            (SlotWidth::Fill, move |slot: ScreenBuilder| {
                column(slot, &entries, leading)
            })
        }),
    )
}

/// Splits a group down the page: the first column is filled before the next.
fn down(entries: &[Entry], count: usize) -> Vec<Vec<Entry>> {
    let rows = entries.len().div_ceil(count).max(1);
    let mut set: Vec<Vec<Entry>> = entries.chunks(rows).map(<[Entry]>::to_vec).collect();
    set.resize(count, Vec::new());
    set
}

/// Whether a screen is drawn whole, with every word on one line of its own.
fn whole(screen: &Screen, metrics: &DisplayMetrics, words: usize) -> bool {
    let checked = screen.diagnostics(metrics, &Chrome::measuring(true));
    let lines = checked
        .layout
        .nodes
        .iter()
        .filter(|node| matches!(node.kind, LayoutKind::RichText(_)) && !node.text_lines.is_empty())
        .count();
    !checked.has_errors() && lines == words
}

fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// How far this puzzle has got, and what was found besides.
pub fn tally(puzzle: &Puzzle, progress: &Progress) -> String {
    let needed = puzzle.needed.len();
    let had = progress.found.len() + progress.shown.len();
    let mut line = format!("{had} of {needed} words");
    if !progress.shown.is_empty() {
        line.push_str(&format!(" · {} shown", progress.shown.len()));
    }
    if progress.extra() > 0 {
        line.push_str(&format!(" · {} extra", progress.extra()));
    }
    line
}

/// The names of the two ways under the bar, with the one on the page marked.
pub fn ways(builder: ScreenBuilder, metrics: &DisplayMetrics, way: Way) -> ScreenBuilder {
    let room = metrics.content_width() / 2 - metrics.space(Space::Tight) * 2;
    let [rules, short] = NAMES;
    let cut = |name: &&str| one_line(name, room, FontSize::Caption) != **name;
    let names = if rules.iter().any(cut) { short } else { rules };
    builder.tabs(
        way as usize,
        WAYS.map(|(_, action)| action).into_iter().zip(names),
    )
}

/// What Enter answers, in the line over the letters.
pub fn answer(outcome: &Outcome, puzzle: &Puzzle) -> String {
    match outcome {
        Outcome::Empty => START.to_owned(),
        Outcome::Short => "Words have four letters or more.".to_owned(),
        Outcome::NoMiddle => format!(
            "Every word uses the middle letter, {}.",
            puzzle.middle().to_ascii_uppercase()
        ),
        Outcome::Unknown => "Not in the word list.".to_owned(),
        Outcome::Again => "Already found.".to_owned(),
        Outcome::Found(index) => {
            let word = puzzle.needed[*index];
            if puzzle.whole(word) {
                format!("Found: {word}, with all seven letters.")
            } else {
                format!("Found: {word}")
            }
        }
        Outcome::Other(word) => format!("An extra word: {word}"),
        Outcome::Unlisted => "Counted as an extra word, and not shown.".to_owned(),
    }
}

/// Everything the playing page draws.
pub struct Page<'a> {
    pub puzzles: &'a [Puzzle],
    pub game: &'a Game,
    pub notice: &'a str,
    /// The word that has just gone in, by its place in the puzzle's list.
    pub newest: Option<usize>,
    /// The last save did not go through.
    pub unsaved: bool,
    pub menu: Menu,
    pub metrics: DisplayMetrics,
}

impl Page<'_> {
    fn puzzle(&self) -> &Puzzle {
        &self.puzzles[self.game.puzzle]
    }

    fn head(&self) -> ScreenBuilder {
        let builder = ScreenBuilder::new("honeycomb").game_top_bar(
            format!("Seven Letters {}", self.game.puzzle + 1),
            self.menu,
            self.more(),
        );
        let builder = ways(builder, &self.metrics, self.game.way);
        if self.unsaved {
            builder
                .banner(BannerLevel::Error, "Your last words are not saved.")
                .banner_action("retry-save", "Retry saving")
        } else {
            builder
        }
    }

    /// The game's own entries in More, after New game.
    fn more(&self) -> Vec<(&'static str, &'static str)> {
        if self.game.finished(self.puzzles) {
            return vec![("puzzles", "Puzzles"), ("list", "Word list")];
        }
        vec![
            ("puzzles", "Puzzles"),
            ("list", "Word list"),
            (
                "hints",
                if self.game.hints {
                    "Hide first letters"
                } else {
                    "Show first letters"
                },
            ),
            ("show-word", "Show a word"),
            ("show-all", "Show all words"),
        ]
    }

    /// The page round its two pictures, with one line between them.
    fn dress(&self, line: &str, words: Sheet, hand: Sheet) -> Screen {
        let builder = words.on(self.head()).fill().rich_text(
            line,
            Vec::new(),
            ParagraphPresentation {
                alignment: ParagraphAlignment::Center,
                ..ParagraphPresentation::PLAIN
            },
        );
        hand.on(builder)
            .action_bar([
                ("erase", "Erase"),
                ("shuffle", "Shuffle"),
                ("enter", "Enter"),
            ])
            .build()
    }

    /// The line over the word in hand: what was answered to the last one, and
    /// when that is over how far the puzzle has got. One line does for both,
    /// which leaves the height to the words.
    fn line(&self) -> String {
        if self.notice.is_empty() {
            tally(self.puzzle(), self.game.progress())
        } else {
            self.notice.to_owned()
        }
    }

    /// Shares the page out, against the longest line it may have to carry.
    pub fn plan(&self) -> Plan {
        const SPARE: i32 = 8;
        let metrics = &self.metrics;
        let puzzle = self.puzzle();
        let widest = |answers: Vec<String>| {
            answers
                .into_iter()
                .max_by_key(|answer| measure_text(answer, FontSize::Body).0)
                .unwrap_or_default()
        };
        let found = (0..puzzle.needed.len()).map(|index| answer(&Outcome::Found(index), puzzle));
        let other = puzzle
            .others
            .iter()
            .map(|word| answer(&Outcome::Other((*word).to_owned()), puzzle));
        let room = [
            widest(found.collect()),
            widest(other.collect()),
            START.to_owned(),
            "00 of 00 words · 00 shown · 000 extra".to_owned(),
        ]
        .iter()
        .map(|line| room_on(metrics, |hand| self.dress(line, Sheet::blank(SPARE), hand)))
        .min()
        .unwrap_or(0);
        Plan::new(metrics, metrics.content_width(), room + SPARE, puzzle)
    }

    pub fn screen(&self, context: &mut Context, plan: &Plan) -> Screen {
        let words = plan.words(&entries(
            self.puzzle(),
            self.game.progress(),
            self.game.hints,
            self.newest,
        ));
        let hand = plan.hand(self.game);
        let letters: Vec<Link> = plan
            .letters()
            .into_iter()
            .enumerate()
            .map(|(place, at)| link(&format!("tile-{place}"), at))
            .chain(
                plan.set(self.game)
                    .into_iter()
                    .enumerate()
                    .map(|(position, at)| link(&format!("word-{position}"), at)),
            )
            .collect();
        let whole = Place::new(
            0,
            0,
            i32::try_from(words.width).unwrap_or(0),
            i32::try_from(words.height).unwrap_or(0),
        );
        let words = Sheet::new(context, LIST, &words, &[link("list", whole)]);
        let hand = Sheet::new(context, PLAY, &hand, &letters);
        match (words, hand) {
            (Some(words), Some(hand)) => self.dress(&self.line(), words, hand),
            _ => self.undrawn(),
        }
    }

    pub fn finished(&self, context: &mut Context) -> Screen {
        let metrics = context.metrics();
        let dress = |sheet: Sheet| {
            sheet
                .on(self.head())
                .bottom_action("next", "Next puzzle")
                .build()
        };
        let canvas = finished(
            &metrics,
            (metrics.content_width(), room_on(&metrics, dress)),
            self.puzzle(),
            self.game.progress(),
        );
        Sheet::new(context, PAGE, &canvas, &[]).map_or_else(|| self.undrawn(), dress)
    }

    fn undrawn(&self) -> Screen {
        self.head()
            .text("The page could not be drawn. Close the app and open it again.")
            .build()
    }
}

/// One line of the word list's own pages.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Line {
    Head(String, String),
    Row(Vec<Entry>),
    Note(String),
}

/// The word list cut into pages for one panel and text size.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct WordList {
    pages: Vec<Vec<Line>>,
    /// How many words stand side by side.
    across: usize,
    pub page: usize,
}

impl WordList {
    pub fn new(puzzle: &Puzzle, progress: &Progress, metrics: &DisplayMetrics) -> Self {
        let count = [3, 2]
            .into_iter()
            .find(|&count| {
                let page = widest(&lines(puzzle, progress, count));
                holds(&page, count, None, metrics)
            })
            .unwrap_or(1);
        let mut rest = lines(puzzle, progress, count);
        let mut pages = Vec::new();
        if holds(&rest, count, None, metrics) {
            pages.push(rest);
            rest = Vec::new();
        }
        while !rest.is_empty() {
            // The largest page that fits, by halving: a page costs a layout,
            // and trying each line in turn would cost dozens.
            let (mut fits, mut over) = (1, rest.len() + 1);
            while over - fits > 1 {
                let middle = usize::midpoint(fits, over);
                if holds(&rest[..middle], count, Some((0, 99)), metrics) {
                    fits = middle;
                } else {
                    over = middle;
                }
            }
            if fits > 1 && fits < rest.len() && matches!(rest[fits - 1], Line::Head(..)) {
                fits -= 1;
            }
            let after = rest.split_off(fits);
            pages.push(std::mem::replace(&mut rest, after));
        }
        Self {
            pages,
            across: count,
            page: 0,
        }
    }

    pub fn turn(&mut self, forward: bool) {
        self.page = if forward {
            (self.page + 1).min(self.pages.len().saturating_sub(1))
        } else {
            self.page.saturating_sub(1)
        };
    }

    /// `started` offers to forget what was found, which is far enough from the
    /// game here not to be tapped by chance.
    pub fn screen(&self, started: bool) -> Screen {
        let position = (self.pages.len() > 1).then_some((self.page, self.pages.len()));
        let page = self
            .pages
            .get(self.page)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let mut screen = list_screen(page, self.across, position);
        if !started {
            if let Some(bar) = &mut screen.top_bar {
                bar.actions.clear();
            }
        }
        screen
    }

    #[cfg(test)]
    pub fn screens(&self) -> Vec<Screen> {
        (0..self.pages.len())
            .map(|page| {
                Self {
                    page,
                    ..self.clone()
                }
                .screen(true)
            })
            .collect()
    }
}

/// The rows with the longest blank and the longest word. Whether these keep
/// to their columns settles it for every other row.
fn widest(lines: &[Line]) -> Vec<Line> {
    let longest = |blank: bool| {
        lines
            .iter()
            .filter_map(|line| {
                let Line::Row(row) = line else {
                    return None;
                };
                row.iter()
                    .filter(|entry| entry.text.starts_with('_') == blank)
                    .map(|entry| entry.text.chars().count())
                    .max()
                    .map(|length| (length, line.clone()))
            })
            .max_by_key(|(length, _)| *length)
            .map(|(_, line)| line)
    };
    [true, false].into_iter().filter_map(longest).collect()
}

fn holds(
    page: &[Line],
    across: usize,
    position: Option<(usize, usize)>,
    metrics: &DisplayMetrics,
) -> bool {
    let words = page
        .iter()
        .map(|line| match line {
            Line::Row(row) => row.len(),
            _ => 0,
        })
        .sum();
    whole(&list_screen(page, across, position), metrics, words)
}

/// The word list line by line, with `count` words across. A group reads down
/// its columns, as it does on the playing page.
fn lines(puzzle: &Puzzle, progress: &Progress, count: usize) -> Vec<Line> {
    let mut lines = Vec::new();
    let rows = |entries: Vec<Entry>, lines: &mut Vec<Line>| {
        let set = down(&entries, count);
        lines.extend((0..set[0].len()).map(|row| {
            Line::Row(
                set.iter()
                    .filter_map(|column| column.get(row).cloned())
                    .collect(),
            )
        }));
    };
    for group in puzzle.lengths() {
        let had = group.clone().filter(|&index| progress.has(index)).count();
        lines.push(Line::Head(
            format!("{} letters", puzzle.needed[group.start].len()),
            format!("{had} of {}", group.len()),
        ));
        rows(
            group
                .map(|index| Entry::needed(puzzle, progress, index))
                .collect(),
            &mut lines,
        );
    }
    if progress.extra() > 0 {
        lines.push(Line::Head(
            "Extra words".to_owned(),
            progress.extra().to_string(),
        ));
        let mut others = progress.others.clone();
        others.sort_unstable();
        rows(
            others
                .into_iter()
                .map(|index| Entry::plain(puzzle.others[index]))
                .collect(),
            &mut lines,
        );
        if !progress.unlisted.is_empty() {
            lines.push(Line::Note(format!(
                "{} not shown.",
                plural(progress.unlisted.len(), "word is", "words are")
            )));
        }
    }
    lines
}

fn list_screen(page: &[Line], across: usize, position: Option<(usize, usize)>) -> Screen {
    let mut builder = ScreenBuilder::new("honeycomb-list")
        .top_bar("Word list")
        .top_bar_action("clear", "Clear puzzle")
        .owns_back(true);
    // Rows that follow one another are set as one block of columns, which
    // keeps their lines as close as those of a paragraph.
    let mut block: Vec<Vec<Entry>> = Vec::new();
    for line in page {
        match line {
            Line::Row(row) => {
                block.resize(across, Vec::new());
                for (column, entry) in block.iter_mut().zip(row) {
                    column.push(entry.clone());
                }
            }
            Line::Head(title, value) => {
                if !block.is_empty() {
                    builder = columns(builder, std::mem::take(&mut block), LIST_LEADING);
                }
                builder = builder.section_with_value(title, value);
            }
            Line::Note(note) => {
                if !block.is_empty() {
                    builder = columns(builder, std::mem::take(&mut block), LIST_LEADING);
                }
                builder = builder.secondary(note);
            }
        }
    }
    if !block.is_empty() {
        builder = columns(builder, block, LIST_LEADING);
    }
    paged(builder, position, "list-previous", "list-next").build()
}

/// The page number and the turns, for a page that is one of many.
pub fn paged(
    builder: ScreenBuilder,
    position: Option<(usize, usize)>,
    previous: &str,
    next: &str,
) -> ScreenBuilder {
    let Some((page, of)) = position else {
        return builder;
    };
    builder.page_turns(previous, next).page_position(
        u16::try_from(page + 1).unwrap_or(u16::MAX),
        u16::try_from(of).unwrap_or(u16::MAX),
    )
}

/// Every puzzle as its own seven letters.
pub fn puzzles(context: &mut Context, game: &Game, puzzles: &[Puzzle], page: usize) -> Screen {
    let metrics = context.metrics();
    let shelf = shelf(&metrics, game.way);
    let page = page.min((puzzles.len() - 1) / shelf.count);
    let first = page * shelf.count;
    let position = Some((page, puzzles.len().div_ceil(shelf.count)));
    let canvas = shelf.draw(&metrics, game, puzzles, first);
    let links: Vec<Link> = (first..puzzles.len().min(first + shelf.count))
        .enumerate()
        .map(|(slot, index)| link(&format!("puzzle-{index}"), shelf.place(slot)))
        .collect();
    let sheet = Sheet::new(context, PAGE, &canvas, &links).unwrap_or_default();
    shelf_page(sheet, position)
}

fn shelf_page(sheet: Sheet, position: Option<(usize, usize)>) -> Screen {
    let builder = ScreenBuilder::new("honeycomb-puzzles")
        .top_bar("Puzzles")
        .owns_back(true);
    paged(
        sheet.on(builder),
        position,
        "puzzles-previous",
        "puzzles-next",
    )
    .build()
}

/// How the page of puzzles is divided on this panel.
pub fn shelf(metrics: &DisplayMetrics, way: Way) -> Shelf {
    let room = room_on(metrics, |sheet| shelf_page(sheet, Some((0, 99))));
    Shelf::new(metrics, metrics.content_width(), room, way)
}

/// A question before something that cannot be taken back.
pub fn question(title: &str, text: &str, action: (&str, &str)) -> Screen {
    ScreenBuilder::new("honeycomb")
        .top_bar("Seven Letters")
        .owns_back(true)
        .heading(title)
        .text(text)
        .divider()
        .action_pair(action, ("play", "Keep playing"))
        .build()
}

/// The rules of the way on the page, and where the other one is.
pub fn rules_text(way: Way, puzzles: usize) -> String {
    let (making, tapping, finding) = match way {
        Way::Middle => (
            "Make words of four letters or more. Every word uses the middle letter, and a letter can be used more than once. At least one word uses all seven.",
            "Tap letters to spell a word, then Enter. Erase takes back the last letter. Shuffle moves the six outer letters.",
            "There is a ruled line for each word to find.",
        ),
        Way::Once => (
            "Make words of four letters or more from the seven letters. Each letter can be used once in a word. At least one word uses all seven.",
            "Tap letters to set a word in the stick, then Enter. Tap a letter in the stick to put it back, or Erase to put back the last one. Shuffle lays the letters in a new order.",
            "There is a row of squares for each word to find. Words of one length stand together, in alphabetical order down the columns.",
        ),
    };
    let (list, first) = match way {
        Way::Middle => (
            "Word list sorts the words by length, with the extra ones. Tapping the lines opens it too.",
            "Show first letters writes on each empty line how its word begins and how many letters it has.",
        ),
        Way::Once => (
            "Word list has the words in plain type, with the extra ones. Tapping the squares opens it too.",
            "Show first letters writes in the squares how each word begins.",
        ),
    };
    format!(
        "{making}

{tapping} A word that is refused stays to be read, and the next letter you tap starts another.

{finding} They are everyday words. Rarer ones are taken too and counted as extra. You never need one. Rude words are counted but not shown.

The names at the top of the page are the two ways to play. Each has {puzzles} puzzles of its own and opens where you left it.

The three dots open the rest. Puzzles goes to any of the {puzzles}. Each keeps what you found.

{list}

{first}

Show a word fills in the shortest one missing. Show all words fills in the rest and ends the puzzle. These words are in italics.

The words are from the ENABLE list and from 12dicts, by Alan Beale. The word forms in 12dicts draw on AGID, copyright 2000 Kevin Atkinson, WordNet 1.6, copyright 1997 Princeton University, and the UK Advanced Cryptics Dictionary, copyright 1993 to 1999 J Ross Beresford. How often a word is met was judged from Google Books Ngram counts, under CC BY 3.0. Rude words were found with a list by Shutterstock, under CC BY 4.0. The notices in full are in apps/honeycomb/licenses at github.com/BandarLabs/Cobalt."
    )
}

pub fn rules(paragraphs: &[String], position: Option<(usize, usize)>) -> Screen {
    let builder = paragraphs.iter().fold(
        ScreenBuilder::new("honeycomb-rules")
            .top_bar(chrome::RULES_LABEL)
            .owns_back(true),
        ScreenBuilder::text,
    );
    paged(builder, position, "rules-previous", "rules-next").build()
}
