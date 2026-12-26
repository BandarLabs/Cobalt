//! Killer Sudoku: no printed digits, only cages and what they add up to.
mod canvas;
mod draw;
mod explain;
mod fit;
mod game;
mod lettering;
pub(crate) mod saved;
mod sheet;
mod steps;
#[cfg(test)]
mod tests;
mod tint;
mod view;
use crate::grid::{cell_name, digit_name, Level, CELLS};
use crate::keep::{Half, Keep};
use crate::pages;
use game::{Game, Puzzle};
use kobo_sdk::game::{self as chrome, Menu, Tap};
use kobo_sdk::{action_id, ActionId, Context, DisplayMetrics};
use kobo_state::record::Error;
use lettering::Lettering;
use std::cell::Cell;
use steps::{Solver, Step};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum View {
    #[default]
    Play,
    /// The board with the ways to make the chosen cage's sum over it.
    Sums,
    Step,
    Puzzles,
    Restart,
    Help,
}

/// The sizes worked out for one panel and text size, and for whether the
/// puzzle is finished, kept until any of them changes.
type Fitted = Cell<Option<(DisplayMetrics, bool, view::Fit)>>;

/// What the pictures already with the runtime show, so that only one that has
/// changed is drawn and sent again.
#[derive(Default)]
struct Held {
    board: Option<draw::BoardArt>,
    keys: Option<draw::KeysArt>,
    sheet: Option<draw::SheetArt>,
}

/// The steps to the next digit, and which page of them is being read.
struct Lesson {
    steps: Vec<Step>,
    page: usize,
    plan: explain::Planned,
}

pub(crate) struct Killer {
    puzzles: Vec<Puzzle>,
    game: Game,
    view: View,
    menu: Menu,
    lesson: Option<Lesson>,
    /// The grade the list of puzzles is showing.
    level: Level,
    /// The page of that list being looked at.
    page: usize,
    /// The digit shaded wherever it stands, while no square is chosen.
    lit: Option<u8>,
    help_page: usize,
    notice: Option<String>,
    keep: Keep,
    letters: Lettering,
    held: Held,
    fitted: Fitted,
}

impl Default for Killer {
    fn default() -> Self {
        Self {
            puzzles: game::pack(),
            game: Game::default(),
            view: View::Play,
            menu: Menu::default(),
            lesson: None,
            level: Level::Easy,
            page: 0,
            lit: None,
            help_page: 0,
            notice: None,
            keep: Keep::new(saved::KEY, saved::LIMIT),
            letters: Lettering::default(),
            held: Held::default(),
            fitted: Fitted::default(),
        }
    }
}

impl Killer {
    #[cfg(test)]
    pub(crate) const fn game(&self) -> &Game {
        &self.game
    }
    fn puzzle(&self) -> &Puzzle {
        &self.puzzles[self.game.puzzle]
    }
    fn finished(&self) -> bool {
        self.game.finished(&self.puzzles)
    }

    /// The runtime may let the pictures go while another app is in front.
    pub(crate) fn forget_pictures(&mut self) {
        self.held = Held::default();
    }

    /// Why Erase did nothing, since the bar has no greyed-out state to show it.
    fn cannot_erase(&self) -> &'static str {
        if self.game.position.selected.is_none() {
            "Choose a square to erase."
        } else {
            "This square is already empty."
        }
    }

    /// Works out the steps to the next digit from what is on the board.
    fn ask_for_step(&mut self) {
        // Steps that start from a wrong digit lead to more wrong digits, each
        // with a reason that reads as if it were sound.
        if self.game.any_wrong(&self.puzzles) {
            self.notice = Some(if self.game.checking {
                "Fix the wrong digit first.".into()
            } else {
                "A digit is wrong. See More.".into()
            });
            return;
        }
        let steps = Solver::new(self.puzzle(), &self.game.position.board).next_digit();
        let Some(steps) = steps else {
            self.notice = Some("No step found.".into());
            return;
        };
        self.game.position.shown = self.game.position.shown.saturating_add(1);
        self.lesson = Some(Lesson {
            steps,
            page: 0,
            plan: explain::Planned::default(),
        });
        self.view = View::Step;
    }

    /// A tap on the board, the digits, the foot bar or the game's own entries
    /// in More.
    fn play_action(&mut self, context: &mut Context, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        if is("retry-save") {
            self.keep.retry(context);
        } else if is("next-puzzle") {
            let next = self.game.next(&self.puzzles);
            self.lit = None;
            self.game.open(next, &self.puzzles);
        } else if is("puzzles") {
            self.open_list(context);
        } else if is("restart") {
            if self.game.position.started() {
                self.view = View::Restart;
            } else {
                self.notice = Some("The board is already empty.".into());
            }
        } else if self.finished() {
            // The rest changes the board or reads from it, and this one is
            // done. Its keys are gone from the screen, but a tap can still be
            // on its way from the board as it was before the last digit.
        } else if is("pencil") {
            self.game.pencil = !self.game.pencil;
        } else if is("erase") {
            if !self.game.erase(&self.puzzles) {
                self.notice = Some(self.cannot_erase().into());
            }
        } else if is("checking") {
            self.game.checking = !self.game.checking;
        } else if is("step") {
            self.ask_for_step();
        } else if is("sums") {
            if self.game.position.selected.is_some() {
                self.view = View::Sums;
            } else {
                self.notice = Some("Choose a square in the cage.".into());
            }
        } else if is("fill-notes") {
            if !self.game.fill_notes(&self.puzzles) {
                self.notice = Some("Nothing to change.".into());
            }
        } else if let Some(cell) = (0..CELLS).find(|&c| is(&cell_name(c))) {
            self.lit = None;
            // The chosen square tapped again opens the ways to make its sum,
            // which is the thing looked up most often in the whole game.
            if self.game.position.selected == Some(cell) {
                self.view = View::Sums;
            }
            self.game.position.selected = Some(cell);
        } else if let Some(digit) = (1..=9).find(|&d| is(&digit_name(d))) {
            if self.game.position.selected.is_none() {
                // With nowhere to write it, a digit key looks for its digit.
                self.lit = (self.lit != Some(digit)).then_some(digit);
            } else if !self.game.enter(digit, &self.puzzles) && self.game.pencil {
                self.notice = Some("Erase this answer to add notes.".into());
            }
        }
    }

    /// Opens the list at the page holding the puzzle being played.
    fn open_list(&mut self, context: &Context) {
        self.level = self.puzzle().level;
        let length = self.sheet_plan(&context.metrics()).page_length();
        self.page = (self.puzzle().number - 1) / length;
        self.view = View::Puzzles;
    }

    fn step_action(&mut self, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        let Some(lesson) = &mut self.lesson else {
            self.view = View::Play;
            return;
        };
        if is("step-next") {
            lesson.page = (lesson.page + 1).min(lesson.plan.last());
        } else if is("step-previous") {
            lesson.page = lesson.page.saturating_sub(1);
        } else if is("step-fill") {
            if let Some((cell, digit)) = lesson.steps.last().and_then(|step| step.answer) {
                self.game.fill(cell, digit, &self.puzzles);
            }
            self.view = View::Play;
        }
    }

    fn list_action(&mut self, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        if let Some(level) = Level::ALL.into_iter().find(|level| is(&level.key())) {
            self.level = level;
            self.page = 0;
        } else if let Some(puzzle) =
            (0..self.puzzles.len()).find(|&index| is(&draw::puzzle_name(index)))
        {
            self.lit = None;
            self.game.open(puzzle, &self.puzzles);
            self.view = View::Play;
        }
    }

    /// Turns the page of whichever screen has pages. Returns false for a
    /// screen that has none, or at either end.
    pub(crate) fn turn(&mut self, context: &Context, forward: bool) -> bool {
        if !self.keep.loaded {
            return false;
        }
        let (page, pages) = match self.view {
            View::Puzzles => self.listed(self.sheet_plan(&context.metrics())).1,
            View::Help => (self.help_page, self.help_pages(context).len()),
            _ => return false,
        };
        let turned = if forward {
            (page + 1).min(pages.saturating_sub(1))
        } else {
            page.saturating_sub(1)
        };
        if self.view == View::Puzzles {
            self.page = turned;
        } else {
            self.help_page = turned;
        }
        turned != page
    }
}

impl Half for Killer {
    fn keep(&self) -> &Keep {
        &self.keep
    }
    fn keep_mut(&mut self) -> &mut Keep {
        &mut self.keep
    }
    fn record(&self) -> Vec<u8> {
        saved::encode(&self.game).expect("validated game fits record bound")
    }
    fn read(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.game = saved::decode(bytes, &self.puzzles)?;
        Ok(())
    }
    fn leave(&mut self) {
        self.menu.close();
        self.notice = None;
        self.lit = None;
    }
    fn play(&mut self, context: &mut Context, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        let before = self.game.clone();
        self.notice = None;
        match self.view {
            View::Play => match self.menu.read(action) {
                Some(Tap::Menu) => {}
                Some(Tap::Undo) => {
                    if !self.game.undo() {
                        self.notice = Some(chrome::NOTHING_TO_UNDO.into());
                    }
                }
                Some(Tap::Rules) => {
                    self.help_page = 0;
                    self.view = View::Help;
                }
                Some(Tap::NewGame) => self.open_list(context),
                None => self.play_action(context, action),
            },
            _ if is("play") || action == ActionId::BACK => self.view = View::Play,
            View::Step => self.step_action(action),
            View::Puzzles if is("page-next") || is("page-previous") => {
                self.turn(context, is("page-next"));
            }
            View::Help => {
                if is(pages::HELP_NEXT) || is(pages::HELP_PREVIOUS) {
                    self.turn(context, is(pages::HELP_NEXT));
                }
            }
            View::Restart => {
                if is("confirm-restart") {
                    self.game.restart();
                    self.view = View::Play;
                }
            }
            View::Puzzles => self.list_action(action),
            View::Sums => {}
        }
        if self.view != View::Step {
            self.lesson = None;
        }
        if before != self.game {
            self.save(context);
        }
    }
}
