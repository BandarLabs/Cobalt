//! The screens of an open game: the board with its notes, the menu over it,
//! the game as text, and the board that waits for a guess.

use crate::chess::{self, Men};
use crate::guess::{possible, Stage};
use crate::prose::{pages, Paragraph, SETTING};
use crate::table::{Table, NEXT_GAME};
use crate::tree::{Game, START};
use kobo_sdk::{Chrome, Context, Glyph, Screen, ScreenBuilder};

pub const PREVIOUS: &str = "previous";
pub const NEXT: &str = "next";
pub const MENU: &str = "menu";
pub const FOLLOWING: &str = "next-game";
pub const WHOLE: &str = "whole-game";
pub const GUESS_WHITE: &str = "guess-white";
pub const GUESS_BLACK: &str = "guess-black";
pub const SHOW_MOVE: &str = "show-move";
pub const TURN_BOARD: &str = "turn-board";
pub const TO_START: &str = "to-start";
pub const TO_END: &str = "to-end";
pub const MORE: &str = "menu-more";
pub const LEAVE_LINE: &str = "leave-line";

/// The action of a move that can be tapped in the text.
pub fn link_name(node: usize) -> String {
    if node == NEXT_GAME {
        FOLLOWING.to_owned()
    } else {
        format!("go-{node}")
    }
}

/// How the board is to be drawn.
#[derive(Clone, Copy, Debug, Default)]
struct Marks<'a> {
    /// Seen from Black's side.
    turned: bool,
    /// The two squares of the last move, or the man that was picked up.
    squares: &'a [u8],
    /// Where that man can go.
    open: &'a [u8],
}

fn glyph(man: u8) -> Option<Glyph> {
    Some(match man {
        b'K' => Glyph::ChessWhiteKing,
        b'Q' => Glyph::ChessWhiteQueen,
        b'R' => Glyph::ChessWhiteRook,
        b'B' => Glyph::ChessWhiteBishop,
        b'N' => Glyph::ChessWhiteKnight,
        b'P' => Glyph::ChessWhitePawn,
        b'k' => Glyph::ChessBlackKing,
        b'q' => Glyph::ChessBlackQueen,
        b'r' => Glyph::ChessBlackRook,
        b'b' => Glyph::ChessBlackBishop,
        b'n' => Glyph::ChessBlackKnight,
        b'p' => Glyph::ChessBlackPawn,
        _ => return None,
    })
}

/// The square drawn at `place`, counted along the rows from the top left.
pub fn square_at(place: u8, turned: bool) -> u8 {
    let (row, column) = (place / 8, place % 8);
    if turned {
        row * 8 + (7 - column)
    } else {
        (7 - row) * 8 + column
    }
}

pub fn square_action(square: u8) -> String {
    format!("square-{}", chess::square_name(square))
}

fn board(screen: ScreenBuilder, men: &Men, marks: Marks) -> ScreenBuilder {
    let cells = (0..64_u8).map(|place| {
        let square = square_at(place, marks.turned);
        let piece = glyph(men[usize::from(square)]);
        let open = marks.open.contains(&square);
        let (label, shown) = if open && piece.is_none() {
            ("Legal square", Some(Glyph::LegalPoint))
        } else {
            (" ", piece)
        };
        let marked = marks.squares.contains(&square) || (open && piece.is_some());
        (square_action(square), label, shown, marked)
    });
    screen.board_with_selection(8, cells)
}

/// A page before anything is on it. The count at its foot is drawn only when
/// there is something to count, and its room is kept either way.
pub fn empty_page() -> ScreenBuilder {
    ScreenBuilder::new("chess-page")
        .reading(true)
        .top_bar(" ")
        .page_turns(PREVIOUS, NEXT)
        .page_position(1, 2)
}

/// The same page with the board on it, for measuring what is left.
pub fn empty_board(game: &Game) -> ScreenBuilder {
    board(empty_page(), &game.setup.men, Marks::default())
}

/// The page that waits for a guess, whose bar stays in view: the strip that
/// calls a hidden bar back lies over the far row of the board, where the
/// owner has to be able to tap.
pub fn empty_question(game: &Game) -> ScreenBuilder {
    let page = ScreenBuilder::new("chess-guess").reading(true).top_bar(" ");
    board(page, &game.setup.men, Marks::default())
}

fn words(mut screen: ScreenBuilder, paragraphs: &[Paragraph]) -> ScreenBuilder {
    for paragraph in paragraphs {
        screen = screen.rich_text_linking(
            paragraph.text.clone(),
            paragraph.spans(),
            SETTING,
            paragraph
                .links
                .iter()
                .map(|link| (link_name(link.node), link.start, link.end)),
        );
    }
    screen
}

impl Table {
    pub fn screen(&self, context: &Context, turned: bool, menu: Option<usize>) -> Screen {
        if let Some(text) = &self.text {
            return self.text_screen(text.page, text.pages.len());
        }
        if self.guess.is_some() {
            return self.guess_screen(context, turned);
        }
        self.game_screen(context, turned, menu)
    }

    fn game_screen(&self, context: &Context, turned: bool, menu: Option<usize>) -> Screen {
        let (page, of) = self.position();
        let mut screen = ScreenBuilder::new("chess-game")
            .reading(true)
            .top_bar(kobo_sdk::drawable(&self.label.name));
        screen = screen.top_bar_overflow(MENU, menu.is_some(), self.menu(context, menu));
        if self.game.has_board() {
            let squares = self.last_squares();
            screen = board(
                screen,
                &self.game.men(self.node),
                Marks {
                    turned,
                    squares: &squares,
                    open: &[],
                },
            );
        }
        let sideways = context.metrics().width > context.metrics().height;
        screen = words(screen, &self.linked(sideways))
            .page_turns(PREVIOUS, NEXT)
            .page_position(page, of);
        screen
            .build()
            .with_own_back(true)
            .with_auto_hidden_top_bar(true)
    }

    /// The words of the page. Held sideways, the board only makes room for
    /// words that can be tapped, so there the page always has some.
    fn linked(&self, sideways: bool) -> Vec<Paragraph> {
        let mut paragraphs = self.words().to_vec();
        let none = paragraphs
            .iter()
            .all(|paragraph| paragraph.links.is_empty());
        if sideways && none {
            if let Some(paragraph) = paragraphs.first_mut() {
                paragraph.links.push(crate::prose::Link {
                    node: self.node,
                    start: 0,
                    end: paragraph.text.len(),
                });
            }
        }
        paragraphs
    }

    fn last_squares(&self) -> Vec<u8> {
        self.game.nodes[self.node]
            .squares
            .map(|(from, to)| vec![from, to])
            .unwrap_or_default()
    }

    /// Everything that is done to a game once rather than at every move.
    fn choices(&self) -> Vec<(&'static str, String)> {
        let node = self.main_node();
        let mut rows = Vec::new();
        if self.aside().is_some() {
            let main = if node == START {
                "Return to the start of the game".to_owned()
            } else {
                format!("Return to {}", self.game.label(node))
            };
            rows.push((LEAVE_LINE, main));
        }
        if self.has_moves() {
            rows.push((WHOLE, "Read the game as text".to_owned()));
            for (name, side, black) in [(GUESS_WHITE, "White", false), (GUESS_BLACK, "Black", true)]
            {
                if possible(&self.game, node, black) {
                    rows.push((name, format!("Guess {side}\u{2019}s moves from here")));
                }
            }
        }
        if self.game.has_board() {
            rows.push((TURN_BOARD, "Turn the board round".to_owned()));
        }
        if self.has_moves() {
            rows.push((TO_START, "Go to the start".to_owned()));
            rows.push((TO_END, "Go to the end".to_owned()));
        }
        rows
    }

    /// The rows of one page of the menu. At the largest sizes of text they do
    /// not all fit on one, and the last row then leads to the rest.
    fn menu(&self, context: &Context, page: Option<usize>) -> Vec<(&'static str, String)> {
        let rows = self.choices();
        let Some(page) = page else {
            return rows;
        };
        let metrics = context.metrics();
        // The menu is laid out as it will be drawn, because its rows wrap and
        // grow with the size of the text.
        let fits = |rows: &[(&'static str, String)]| {
            !ScreenBuilder::new("chess-menu")
                .reading(true)
                .top_bar(" ")
                .top_bar_overflow(MENU, true, rows.to_vec())
                .build()
                .with_auto_hidden_top_bar(true)
                .diagnostics(&metrics, &Chrome::with_back(true))
                .has_errors()
        };
        if rows.len() < 2 || fits(&rows) {
            return rows;
        }
        let with_more = |part: &[(&'static str, String)]| {
            let mut part = part.to_vec();
            part.push((MORE, "More choices".to_owned()));
            part
        };
        let mut pages = Vec::new();
        let mut left = rows.as_slice();
        while !left.is_empty() {
            let most = (1..=left.len())
                .rev()
                .find(|count| fits(&with_more(&left[..*count])))
                .unwrap_or(1);
            let (shown, rest) = left.split_at(most);
            pages.push(with_more(shown));
            left = rest;
        }
        let page = page % pages.len();
        pages.swap_remove(page)
    }

    fn text_screen(&self, page: usize, of: usize) -> Screen {
        let shown = self
            .text
            .as_ref()
            .and_then(|text| text.pages.get(page))
            .map_or(&[][..], Vec::as_slice);
        let short = |number: usize| u16::try_from(number).unwrap_or(u16::MAX);
        let screen = ScreenBuilder::new("chess-text")
            .reading(true)
            .top_bar(kobo_sdk::drawable(&self.label.name));
        words(screen, shown)
            .page_turns(PREVIOUS, NEXT)
            .page_position(short(page + 1), short(of))
            .build()
            .with_own_back(true)
            .with_auto_hidden_top_bar(true)
    }

    fn guess_screen(&self, context: &Context, turned: bool) -> Screen {
        let Some(guess) = &self.guess else {
            return self.game_screen(context, turned, None);
        };
        let mut screen = ScreenBuilder::new("chess-guess")
            .reading(true)
            .top_bar(kobo_sdk::drawable(&self.standing()));
        let lifted = guess.lifted.map(|square| vec![square]);
        let open = guess
            .lifted
            .and_then(|square| {
                let position = self.game.nodes[self.node].position.as_ref()?;
                Some(chess::destinations(position, square))
            })
            .unwrap_or_default();
        screen = board(
            screen,
            &self.game.men(self.node),
            Marks {
                turned,
                squares: &lifted.unwrap_or_else(|| self.last_squares()),
                open: &open,
            },
        );
        screen = match guess.stage {
            Stage::Reading => words(screen, self.words()).page_turns(PREVIOUS, NEXT),
            Stage::Over => words(screen, &[Paragraph::plain(self.question(false))]),
            // On the line itself rather than on a button, because giving up
            // is not what the page is for.
            Stage::Asking => {
                let asked = |brief: bool| format!("{} Show the move.", self.question(brief));
                let metrics = context.metrics();
                let whole = Paragraph::plain(asked(false));
                let fits = pages(&[whole], self.room(&metrics), &metrics).len() == 1;
                let text = asked(!fits);
                let end = text.len() - 1;
                let start = end - "Show the move".len();
                screen.rich_text_linking(text, Vec::new(), SETTING, [(SHOW_MOVE, start, end)])
            }
        };
        screen.build().with_own_back(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_board_is_seen_from_either_side() {
        assert_eq!(chess::square_name(square_at(0, false)), "a8");
        assert_eq!(chess::square_name(square_at(63, false)), "h1");
        assert_eq!(chess::square_name(square_at(0, true)), "h1");
        assert_eq!(chess::square_name(square_at(63, true)), "a8");
    }
}
