//! What stands beside the board, as words, and how it is divided into pages.
//!
//! The moves and the notes are set the way a chess book sets them: the moves
//! of the game in bold, and other lines inside brackets in the notes that
//! mention them. The first move of such a line is underlined, and a tap on it
//! plays the line on the board.

use crate::tree::{Game, Note, Outcome, START};
use kobo_ui::{
    DisplayMetrics, Face, FontSize, ParagraphPresentation, RichTextSpan, TextPresentation,
};

/// A stretch of a paragraph that goes to a move when it is tapped.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Link {
    pub node: usize,
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Paragraph {
    pub text: String,
    /// The bold parts.
    pub strong: Vec<(usize, usize)>,
    pub links: Vec<Link>,
}

impl Paragraph {
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }

    pub fn bold(text: impl Into<String>) -> Self {
        let text = text.into();
        Self {
            strong: vec![(0, text.len())],
            text,
            links: Vec::new(),
        }
    }

    pub fn spans(&self) -> Vec<RichTextSpan> {
        self.strong
            .iter()
            .map(|&(start, end)| RichTextSpan {
                start,
                end,
                presentation: TextPresentation {
                    strong: true,
                    ..TextPresentation::default()
                },
            })
            .collect()
    }

    /// Part of the paragraph, with its bold runs and links moved to suit.
    fn piece(&self, from: usize, to: usize) -> Self {
        let within = |start: usize, end: usize| {
            let start = start.clamp(from, to) - from;
            let end = end.clamp(from, to) - from;
            (start < end).then_some((start, end))
        };
        Self {
            text: self.text[from..to].to_owned(),
            strong: self
                .strong
                .iter()
                .filter_map(|&(start, end)| within(start, end))
                .collect(),
            links: self
                .links
                .iter()
                .filter_map(|link| {
                    within(link.start, link.end).map(|(start, end)| Link {
                        node: link.node,
                        start,
                        end,
                    })
                })
                .collect(),
        }
    }
}

/// Words from a file as the page prints them. A character the typeface has no
/// letter for would be an empty box, so it is replaced, and a typewriter's
/// straight quotation marks become a printer's.
pub fn printed(words: &str) -> String {
    quoted(&kobo_ui::drawable_in(words, Face::Reading))
}

/// The same for the face that lists and titles are set in.
pub fn listed(words: &str) -> String {
    quoted(&kobo_sdk::drawable(words))
}

fn quoted(words: &str) -> String {
    let mut text = String::with_capacity(words.len());
    for letter in words.chars() {
        let opens = text.chars().next_back().is_none_or(|before| {
            before.is_whitespace() || matches!(before, '(' | '[' | '\u{2014}')
        });
        text.push(match (letter, opens) {
            ('\'', true) => '\u{2018}',
            ('\'', false) => '\u{2019}',
            ('"', true) => '\u{201c}',
            ('"', false) => '\u{201d}',
            _ => letter,
        });
    }
    text
}

/// Paragraphs being written one after another.
#[derive(Debug, Default)]
struct Writer {
    done: Vec<Paragraph>,
    now: Paragraph,
}

impl Writer {
    /// Adds words with a space before them where one belongs, and says where
    /// they landed.
    fn add(&mut self, words: &str) -> (usize, usize) {
        // A file can hold any character there is, and one the page has no
        // letter for would be drawn as an empty box.
        let words = printed(words);
        let words = words.as_str();
        let text = &mut self.now.text;
        let closes =
            words.starts_with([')', ',', '.', ';', ':', '!', '?']) && !words.starts_with("..");
        if !text.is_empty() && !text.ends_with(['(', ' ']) && !closes {
            text.push(' ');
        }
        let start = text.len();
        text.push_str(words);
        (start, text.len())
    }

    fn strong(&mut self, words: &str) -> (usize, usize) {
        let (start, end) = self.add(words);
        // Moves that follow one another are one bold run with its spaces.
        match self.now.strong.last_mut() {
            Some(last) if last.1 + 1 == start => last.1 = end,
            _ => self.now.strong.push((start, end)),
        }
        (start, end)
    }

    fn link(&mut self, node: usize, (start, end): (usize, usize)) {
        self.now.links.push(Link { node, start, end });
    }

    fn words(&mut self, words: &str) {
        for (index, part) in words.split("\n\n").enumerate() {
            if index > 0 {
                self.end();
            }
            if !part.trim().is_empty() {
                self.add(part.trim());
            }
        }
    }

    fn end(&mut self) {
        if !self.now.text.is_empty() {
            self.done.push(std::mem::take(&mut self.now));
        }
    }

    fn finish(mut self) -> Vec<Paragraph> {
        self.end();
        self.done
    }

    /// Everything said after a move: words, and other lines in brackets with
    /// whatever is said inside them.
    fn notes(&mut self, game: &Game, node: usize) {
        let mut steps = vec![Step::Notes(node, 0)];
        while let Some(step) = steps.pop() {
            match step {
                Step::Close => {
                    self.add(")");
                }
                Step::Notes(node, index) => match game.nodes[node].notes.get(index) {
                    Some(Note::Words(words)) => {
                        self.words(words);
                        steps.push(Step::Notes(node, index + 1));
                    }
                    Some(Note::Line(first)) => {
                        steps.push(Step::Notes(node, index + 1));
                        steps.push(Step::Close);
                        steps.push(Step::Move(*first, true));
                        self.add("(");
                        self.words(&game.nodes[*first].lead);
                    }
                    None => {}
                },
                Step::Move(node, numbered) => {
                    let entry = &game.nodes[node];
                    let black = game.number(entry.ply).1.is_black();
                    let place = if numbered || !black {
                        self.add(&game.label(node))
                    } else {
                        self.add(&format!("{}{}", entry.san, entry.marks))
                    };
                    if entry.host.is_some() {
                        self.link(node, place);
                    }
                    if let Some(next) = entry.next {
                        steps.push(Step::Move(next, !entry.notes.is_empty()));
                    }
                    steps.push(Step::Notes(node, 0));
                }
            }
        }
    }
}

/// What is left to write, the next thing last. A list of work rather than a
/// function calling itself, because a file decides how deep it goes.
#[derive(Clone, Copy, Debug)]
enum Step {
    Move(usize, bool),
    Notes(usize, usize),
    Close,
}

/// How many half moves without a note are repeated in front of one, so that a
/// page without a note still says how the game got there.
const RUN: usize = 8;

/// The words for one stop of the game: the move just made, and its notes.
pub fn at(game: &Game, node: usize) -> Vec<Paragraph> {
    let mut writer = Writer::default();
    if node != START {
        let mut run = vec![node];
        if game.nodes[node].notes.is_empty() {
            let mut before = node;
            while run.len() < RUN && game.nodes[before].host.is_none() {
                before = game.nodes[before].parent;
                if before == START || !game.nodes[before].notes.is_empty() {
                    break;
                }
                run.push(before);
            }
            run.reverse();
        }
        for (index, step) in run.iter().enumerate() {
            let entry = &game.nodes[*step];
            let words = if index == 0 || !game.number(entry.ply).1.is_black() {
                game.label(*step)
            } else {
                format!("{}{}", entry.san, entry.marks)
            };
            if *step == node {
                writer.strong(&words);
            } else {
                writer.add(&words);
            }
        }
    }
    writer.notes(game, node);
    writer.finish()
}

/// The end of a game: who won, or what is wrong with the file.
pub fn ending(game: &Game) -> Vec<Paragraph> {
    let mut end = Vec::new();
    if let Some(problem) = &game.problem {
        end.push(Paragraph::plain(problem.clone()));
    }
    if game.outcome != Outcome::Unknown {
        end.push(Paragraph::plain(format!("{}.", game.outcome.sentence())));
    }
    end
}

/// The whole game as a book would print it. Each run of moves begins with a
/// move that can be tapped to see it on the board.
pub fn whole(game: &Game) -> Vec<Paragraph> {
    let mut writer = Writer::default();
    writer.notes(game, START);
    writer.end();
    let mut fresh = true;
    for node in game.moves() {
        let entry = &game.nodes[node];
        if fresh || !game.number(entry.ply).1.is_black() {
            let place = writer.strong(&game.label(node));
            if fresh {
                writer.link(node, place);
            }
        } else {
            writer.strong(&format!("{}{}", entry.san, entry.marks));
        }
        fresh = !entry.notes.is_empty();
        if fresh {
            writer.notes(game, node);
            writer.end();
        }
    }
    let mut paragraphs = writer.finish();
    paragraphs.extend(ending(game));
    paragraphs
}

/// The room a page of words has.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Room {
    pub width: i32,
    pub height: i32,
    /// The space between two paragraphs.
    pub gap: i32,
}

/// Divides paragraphs into pages, line by line, with the same measure the
/// screen is drawn by. There is always at least one page.
pub fn pages(
    paragraphs: &[Paragraph],
    room: Room,
    metrics: &DisplayMetrics,
) -> Vec<Vec<Paragraph>> {
    kobo_ui::with_text_scale(metrics.text_scale, || {
        kobo_ui::with_reading_scale(metrics.text_scale, || divide(paragraphs, room))
    })
}

fn divide(paragraphs: &[Paragraph], room: Room) -> Vec<Vec<Paragraph>> {
    let line_height = FontSize::Body.line_height_in(Face::Reading).max(1);
    let mut pages = Vec::new();
    let mut page: Vec<Paragraph> = Vec::new();
    let mut used = 0;
    // On a page of any length a paragraph should not leave its first line
    // behind. Under a board there are too few lines to waste one.
    let roomy = room.height / line_height > 10;
    for paragraph in paragraphs {
        let mut lines = lines(paragraph, room.width).into_iter().peekable();
        while lines.peek().is_some() {
            let gap = if page.is_empty() { 0 } else { room.gap };
            let fits = usize::try_from((room.height - used - gap) / line_height).unwrap_or(0);
            let left = lines.len();
            // Nor should a heading be left without what it is the heading of.
            let heads = paragraph.strong == [(0, paragraph.text.len())];
            let lonely = roomy && ((fits == 1 && left > 1) || (heads && fits < left + 2));
            if (fits == 0 || lonely) && !page.is_empty() {
                pages.push(std::mem::take(&mut page));
                used = 0;
                continue;
            }
            let taken = lines.by_ref().take(fits.max(1)).collect::<Vec<_>>();
            if let (Some(first), Some(last)) = (taken.first(), taken.last()) {
                page.push(paragraph.piece(first.0, last.1));
                used += gap + line_height * i32::try_from(taken.len()).unwrap_or(1);
            }
        }
    }
    if !page.is_empty() || pages.is_empty() {
        pages.push(page);
    }
    pages
}

/// Where each line of a paragraph starts and ends.
fn lines(paragraph: &Paragraph, width: i32) -> Vec<(usize, usize)> {
    let line_height = FontSize::Body.line_height_in(Face::Reading).max(1);
    let mut from = 0;
    kobo_ui::wrap_rich_text(
        &paragraph.text,
        &paragraph.spans(),
        width,
        FontSize::Body,
        Face::Reading,
        &[],
        line_height,
    )
    .into_iter()
    .filter(|line| !line.is_empty())
    .filter_map(|line| {
        let start = from + paragraph.text.get(from..)?.find(&line)?;
        from = start + line.len();
        Some((start, from))
    })
    .collect()
}

/// How a paragraph of notes is set.
pub const SETTING: ParagraphPresentation = ParagraphPresentation::PLAIN;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pgn;

    fn texts(paragraphs: &[Paragraph]) -> Vec<&str> {
        paragraphs
            .iter()
            .map(|paragraph| paragraph.text.as_str())
            .collect()
    }

    #[test]
    fn a_note_is_set_as_a_book_sets_it_with_its_lines_in_brackets() {
        let game = pgn::read(
            b"1. e4 e5 2. Nf3 {Better than} (2. f4 {which is bold} 2... exf4 3. Nf3 (3. Bc4 {also}) 3... g5) {in every way.} *",
        );
        let knight = game.moves()[2];
        let paragraphs = at(&game, knight);
        assert_eq!(
            texts(&paragraphs),
            ["2. Nf3 Better than (2. f4 which is bold 2... exf4 3. Nf3 (3. Bc4 also) 3... g5) in every way."]
        );
        let paragraph = &paragraphs[0];
        assert_eq!(paragraph.strong, [(0, 6)]);
        let links = paragraph
            .links
            .iter()
            .map(|link| &paragraph.text[link.start..link.end])
            .collect::<Vec<_>>();
        assert_eq!(links, ["2. f4", "3. Bc4"]);
    }

    #[test]
    fn a_move_without_a_note_is_given_with_the_moves_that_led_to_it() {
        let game = pgn::read(b"1. e4 {Good.} e5 2. Nf3 Nc6 3. Bb5 a6 *");
        let moves = game.moves();
        assert_eq!(texts(&at(&game, moves[3])), ["1... e5 2. Nf3 Nc6"]);
        assert_eq!(at(&game, moves[3])[0].strong, [(15, 18)]);
        assert_eq!(texts(&at(&game, moves[0])), ["1. e4 Good."]);
        assert!(at(&game, START).is_empty());
    }

    #[test]
    fn paragraphs_in_a_note_stay_apart() {
        let game = pgn::read(b"1. e4 {One.\n\nTwo.} *");
        assert_eq!(texts(&at(&game, 1)), ["1. e4 One.", "Two."]);
    }

    #[test]
    fn the_whole_game_breaks_after_each_note_and_gives_the_result() {
        let game = pgn::read(b"{Before.} 1. e4 e5 {Here.} 2. Nf3 Nc6 1-0");
        let paragraphs = whole(&game);
        assert_eq!(
            texts(&paragraphs),
            ["Before.", "1. e4 e5 Here.", "2. Nf3 Nc6", "White won."]
        );
        assert_eq!(paragraphs[1].links.len(), 1);
        assert_eq!(paragraphs[1].strong, [(0, 8)]);
    }

    #[test]
    fn a_very_long_nest_of_lines_is_written_without_running_out_of_stack() {
        let mut text = String::from("1. e4 ");
        for _ in 0..3_000 {
            text.push_str("({x} 1. d4 {y} ");
        }
        let game = pgn::read(text.as_bytes());
        assert!(!at(&game, 1).is_empty());
    }

    #[test]
    fn a_piece_of_a_paragraph_keeps_only_the_links_inside_it() {
        let paragraph = Paragraph {
            text: "one two three".to_owned(),
            strong: vec![(0, 7)],
            links: vec![Link {
                node: 9,
                start: 8,
                end: 13,
            }],
        };
        let piece = paragraph.piece(4, 13);
        assert_eq!(piece.text, "two three");
        assert_eq!(piece.strong, [(0, 3)]);
        assert_eq!((piece.links[0].start, piece.links[0].end), (4, 9));
        assert!(paragraph.piece(0, 3).links.is_empty());
    }

    #[test]
    fn dividing_into_pages_loses_no_words() {
        let game = pgn::read(
            b"1. e4 {A sentence that is long enough to need several lines on any page, and then some more of it, so that the page has to be turned at least once before it ends.\n\nAnd a second one after it.} *",
        );
        let paragraphs = at(&game, 1);
        let metrics = kobo_ui::CLARA_BW_METRICS;
        let room = Room {
            width: 400,
            height: 160,
            gap: 12,
        };
        let pages = pages(&paragraphs, room, &metrics);
        assert!(pages.len() > 1);
        let words = |paragraphs: &[Paragraph]| {
            paragraphs
                .iter()
                .flat_map(|paragraph| paragraph.text.split_whitespace())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        let divided = pages
            .iter()
            .flat_map(|page| words(page))
            .collect::<Vec<_>>();
        assert_eq!(divided, words(&paragraphs));
    }

    #[test]
    fn a_heading_goes_to_the_next_page_with_what_it_is_the_heading_of() {
        let metrics = kobo_ui::CLARA_BW_METRICS;
        let line = kobo_ui::with_text_scale(metrics.text_scale, || {
            FontSize::Body.line_height_in(Face::Reading)
        });
        let mut paragraphs = vec![Paragraph::plain("Words."); 11];
        paragraphs.push(Paragraph::bold("Heading"));
        paragraphs.push(Paragraph::plain("What it is about."));
        let room = Room {
            width: 900,
            height: 12 * line,
            gap: 0,
        };
        let pages = pages(&paragraphs, room, &metrics);
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[1][0].text, "Heading");
    }

    #[test]
    fn straight_quotation_marks_are_printed_as_a_book_prints_them() {
        assert_eq!(printed("Queen's Gambit"), "Queen\u{2019}s Gambit");
        assert_eq!(
            printed("the \"opposition\" (or 'move')"),
            "the \u{201c}opposition\u{201d} (or \u{2018}move\u{2019})"
        );
    }
}
