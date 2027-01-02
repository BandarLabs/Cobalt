//! Sitting down at a game: opening one, going on to the next, and what a tap
//! does while it is open. Every change of the board is remembered at once.

use crate::fetch::{Fetch, Opening};
use crate::index::Entry;
use crate::library::Place;
use crate::lists::Kind;
use crate::pgn;
use crate::prose::printed;
use crate::reading;
use crate::table::{Label, Table, Turn, NEXT_GAME};
use crate::tree::{Game, START};
use crate::{App, View};
use kobo_sdk::{action_id, ActionId, Context};

fn number(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

impl App {
    /// Opens a game from its first move, or where it was left if it is the
    /// one the owner was last in.
    pub fn open_at(&mut self, context: &mut Context, index: u32) {
        let place = self
            .open
            .as_ref()
            .and_then(|open| self.library.place(&open.source()))
            .filter(|place| place.game == index);
        let whole = |number: u32| usize::try_from(number).unwrap_or(usize::MAX);
        let opening = Opening {
            index,
            node: place.map_or(START, |place| whole(place.node)),
            page: place.map_or(0, |place| whole(place.page)),
            guessing: place.and_then(|place| place.guessing),
            ..Opening::default()
        };
        self.open_game(context, opening);
    }

    pub fn open_game(&mut self, context: &mut Context, opening: Opening) {
        let Some(open) = &self.open else {
            return;
        };
        self.menu = None;
        match &open.kind {
            Kind::Book {
                book,
                entries,
                items,
            } => {
                let at = usize::try_from(opening.index).unwrap_or(usize::MAX);
                let Some(entry) = entries.get(at) else {
                    return;
                };
                // The first of a section of examples opens the section.
                let section = |at: usize| {
                    items
                        .iter()
                        .find(|item| item.first == at)
                        .map(|item| &item.title)
                        .filter(|title| **title == entries[at].section)
                };
                let following = entries
                    .get(at + 1)
                    .map(|next| section(at + 1).cloned().unwrap_or_else(|| next.name()));
                let label = Label {
                    source: open.source(),
                    index: opening.index,
                    name: printed(&entry.name()),
                    section: section(at).map(|title| printed(title)).unwrap_or_default(),
                    following: following.map(|name| printed(&name)),
                };
                let game = book.game(entry);
                self.seat(context, label, game, &opening);
            }
            Kind::File { id, .. } => {
                let id = *id;
                // A game that is still open stays on the page until the next
                // one has been read.
                if self.view != View::Game {
                    self.table = None;
                }
                self.fetch = Some(Fetch::game(context, id, opening));
                self.view = View::Game;
            }
        }
    }

    /// Opens a game that has been read from a file.
    pub fn seat_from_file(&mut self, context: &mut Context, opening: &Opening) {
        let Some(open) = &self.open else {
            return;
        };
        let mut game = pgn::read(&opening.bytes);
        if opening.cut && game.problem.is_none() {
            game.problem = Some("The rest of this game is too long to be read here.".to_owned());
        }
        let label = Label {
            source: open.source(),
            index: opening.index,
            name: printed(&opening.entry.name()),
            section: String::new(),
            following: opening
                .following
                .as_ref()
                .map(Entry::name)
                .map(|name| printed(&name)),
        };
        self.seat(context, label, game, opening);
    }

    fn seat(&mut self, context: &mut Context, label: Label, game: Game, opening: &Opening) {
        let mut table = Table::new(context, label, game, opening.node, opening.page);
        if let Some(tally) = opening.guessing {
            table.resume_guessing(context, tally);
        }
        self.table = Some(table);
        self.view = View::Game;
        if let Some(open) = &mut self.open {
            open.at = opening.index;
        }
        self.remember(context);
    }

    fn remember(&mut self, context: &mut Context) {
        let Some(table) = &self.table else {
            return;
        };
        self.library.remember(Place {
            source: table.label.source.clone(),
            game: table.label.index,
            node: number(table.node),
            page: number(table.page),
            name: table.place_name(),
            guessing: table.guess.as_ref().map(|guess| guess.tally),
        });
        self.library.open = true;
        self.save(context);
    }

    /// Goes back from whatever is over the board, and then from the board to
    /// the list it was opened from.
    pub fn back_from_game(&mut self, context: &mut Context) {
        if self.menu.take().is_some() {
            return;
        }
        if let Some(table) = &mut self.table {
            if table.text.take().is_some() {
                return;
            }
            if table.guess.is_some() {
                table.stop_guessing(context);
                self.remember(context);
                return;
            }
        }
        self.table = None;
        self.library.open = false;
        self.save(context);
        if self.search.is_some() {
            self.fetch = None;
            self.view = View::Found;
        } else {
            self.show_list(context);
        }
    }

    pub fn turn_game(&mut self, context: &mut Context, forward: bool) -> bool {
        // The next game is on its way, and this one is no longer the page
        // that was meant.
        if self.menu.is_some() || self.fetch.as_ref().is_some_and(Fetch::is_game) {
            return false;
        }
        let Some(table) = &mut self.table else {
            return false;
        };
        if table.text.is_some() {
            return table.turn_text(forward);
        }
        if table.guess.is_some() {
            let moved = table.read_on(context, forward);
            if moved {
                self.remember(context);
            }
            return moved;
        }
        match table.turn(context, forward) {
            Turn::Moved => {
                self.remember(context);
                true
            }
            Turn::NextGame => self.beside(context, true),
            Turn::PreviousGame => self.beside(context, false),
        }
    }

    /// Opens the game after this one at its start, or the one before it at
    /// its end. Says whether the page changed already.
    fn beside(&mut self, context: &mut Context, forward: bool) -> bool {
        let (Some(open), Some(table)) = (&self.open, &self.table) else {
            return false;
        };
        let at = table.label.index;
        let index = if forward {
            at.checked_add(1).filter(|next| *next < open.count())
        } else {
            at.checked_sub(1)
        };
        let Some(index) = index else {
            return false;
        };
        let place = if forward { 0 } else { usize::MAX };
        self.open_game(
            context,
            Opening {
                index,
                node: place,
                page: place,
                ..Opening::default()
            },
        );
        self.fetch.is_none()
    }

    /// A tap on the board, a move in the text or a row of the menu.
    pub fn tapped_game(&mut self, context: &mut Context, action: ActionId) -> bool {
        let is = |name: &str| action == action_id(name);
        let square = (0..64_u8).find(|square| is(&reading::square_action(*square)));
        if is(reading::MENU) {
            self.menu = Some(0);
            return true;
        }
        if is(reading::MORE) {
            self.menu = self.menu.map(|page| page + 1);
            return self.menu.is_some();
        }
        if is(reading::FOLLOWING) {
            return self.beside(context, true);
        }
        if is(reading::TURN_BOARD) {
            self.menu = None;
            self.library.turned = !self.library.turned;
            self.save(context);
            return true;
        }
        if let Some(square) = square {
            return self.touched(context, square);
        }
        let Some(table) = &mut self.table else {
            return false;
        };
        if is(reading::WHOLE) {
            table.open_text(context);
            self.menu = None;
            return true;
        }
        if is(reading::GUESS_WHITE) || is(reading::GUESS_BLACK) {
            table.start_guessing(context, is(reading::GUESS_BLACK));
        } else if is(reading::SHOW_MOVE) {
            table.show_move(context);
        } else if is(reading::LEAVE_LINE) {
            table.leave_line(context);
        } else if is(reading::TO_START) {
            table.go(context, START, None);
        } else if is(reading::TO_END) {
            let last = table.last();
            table.go(context, last, None);
        } else {
            let shown = match &table.text {
                Some(text) => text.pages.get(text.page).map_or(&[][..], Vec::as_slice),
                None => table.words(),
            };
            let node = shown
                .iter()
                .flat_map(|paragraph| &paragraph.links)
                .map(|link| link.node)
                .find(|node| *node != NEXT_GAME && is(&reading::link_name(*node)));
            let Some(node) = node else {
                return false;
            };
            table.text = None;
            table.go(context, node, None);
        }
        self.menu = None;
        self.remember(context);
        true
    }

    /// The board fills the page, so while a game is read its sides turn the
    /// moves as the sides of any page do, and its middle opens the menu.
    fn touched(&mut self, context: &mut Context, square: u8) -> bool {
        let Some(table) = &mut self.table else {
            return false;
        };
        if table.guess.is_some() {
            let changed = table.touch(context, square);
            if changed {
                self.remember(context);
                return true;
            }
            // While a note is read the board has nothing to move, and a tap
            // on it goes on like a tap beside it.
            return self.turn_game(context, true);
        }
        let file = square % 8;
        let column = if self.library.turned { 7 - file } else { file };
        match column {
            0..=2 => self.turn_game(context, false),
            3 | 4 => {
                self.menu = Some(0);
                true
            }
            _ => self.turn_game(context, true),
        }
    }
}
