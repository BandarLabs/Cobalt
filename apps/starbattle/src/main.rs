//! Star Battle: a few stars in every row, column and region, none touching.
mod canvas;
mod draw;
mod explain;
mod fit;
mod game;
mod lettering;
mod recover;
mod saved;
mod sheet;
mod steps;
#[cfg(test)]
mod tests;
mod tint;
mod view;
use game::{Game, Puzzle, Tool, SIDES};
use kobo_sdk::game::{self as chrome, Menu, Tap};
use kobo_sdk::{action_id, ActionId, Context, DisplayMetrics, KoboApp, StoreResult};
use kobo_state::draft::{Draft, Status};
use lettering::Lettering;
use std::cell::Cell;
use std::process::ExitCode;
use steps::Step;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum View {
    #[default]
    Play,
    Step,
    Puzzles,
    Help,
}

/// A square's size worked out for one panel, text size, size of board, and for
/// whether the puzzle is finished, kept until any of them changes.
type Fitted = Cell<Option<((DisplayMetrics, usize, bool), i32)>>;

/// What the pictures already with the runtime show, so that only one that has
/// changed is drawn and sent again.
#[derive(Default)]
struct Held {
    board: Option<draw::BoardArt>,
    sheet: Option<draw::SheetArt>,
}

/// A step, and which page of its explanation is being read.
struct Lesson {
    step: Step,
    page: usize,
    plan: explain::Planned,
}

struct App {
    puzzles: Vec<Puzzle>,
    game: Game,
    view: View,
    menu: Menu,
    lesson: Option<Lesson>,
    /// The size of board the list of puzzles is showing.
    side: usize,
    /// The page of that list being looked at.
    page: usize,
    help_page: usize,
    notice: Option<String>,
    draft: Draft,
    active: Option<u64>,
    loaded: bool,
    load_error: Option<String>,
    set_aside: recover::SetAside,
    letters: Lettering,
    held: Held,
    fitted: Fitted,
}

impl Default for App {
    fn default() -> Self {
        Self {
            puzzles: game::pack(),
            game: Game::default(),
            view: View::Play,
            menu: Menu::default(),
            lesson: None,
            side: SIDES[0],
            page: 0,
            help_page: 0,
            notice: None,
            draft: Draft::restored(Vec::new(), saved::LIMIT).expect("bounded empty draft"),
            active: None,
            loaded: false,
            load_error: None,
            set_aside: recover::SetAside::default(),
            letters: Lettering::default(),
            held: Held::default(),
            fitted: Fitted::default(),
        }
    }
}

impl App {
    fn save(&mut self, context: &mut Context) {
        let bytes =
            saved::encode(&self.game, &self.puzzles).expect("validated game fits record bound");
        self.draft.replace(bytes).expect("bounded game draft");
        self.pump(context);
    }
    fn pump(&mut self, context: &mut Context) {
        if let Some(write) = self.draft.begin() {
            self.active = Some(write.revision);
            context.store().save(saved::KEY, write.bytes);
        }
    }
    fn save_failed(&self) -> bool {
        matches!(self.draft.status(), Status::Failed(_))
    }
    fn puzzle(&self) -> &Puzzle {
        &self.puzzles[self.game.puzzle]
    }
    fn finished(&self) -> bool {
        self.game.finished(&self.puzzles)
    }

    fn show(&mut self, context: &mut Context) {
        if self.loaded {
            self.put_pictures(context);
        }
        context.set_screen(self.screen(context));
    }

    /// Works out the next step from the stars and dots on the board.
    fn ask_for_step(&mut self) {
        // A step that starts from a wrong mark leads to more wrong marks, each
        // with a reason that reads as if it were sound.
        if self.game.wrong(&self.puzzles) != 0 {
            self.notice = Some(if self.game.checking {
                "Fix the wrong mark first.".into()
            } else {
                "A mark is wrong. See More.".into()
            });
            return;
        }
        let position = &self.game.position;
        let Some(step) = steps::next_step(self.puzzle(), position.stars, position.dots) else {
            self.notice = Some("No step found.".into());
            return;
        };
        self.game.position.shown = self.game.position.shown.saturating_add(1);
        self.lesson = Some(Lesson {
            step,
            page: 0,
            plan: explain::Planned::default(),
        });
        self.view = View::Step;
    }

    /// A tap on the board, the two marks, the foot bar or the game's own
    /// entries in More.
    fn play_action(&mut self, context: &mut Context, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        if is("retry-save") {
            self.draft.retry();
            self.pump(context);
        } else if is("next-puzzle") {
            let next = self.game.next(&self.puzzles);
            self.game.open(next, &self.puzzles);
        } else if is("puzzles") {
            self.open_list(context);
        } else if is("restart") {
            if self.game.position.started() {
                self.game.restart();
                self.notice = Some("Cleared. Undo brings it back.".into());
            } else {
                self.notice = Some("The board is already empty.".into());
            }
        } else if self.finished() {
            // The rest changes the board or reads from it, and this one is
            // done. Its keys are gone from the screen, but a tap can still be
            // on its way from the board as it was before the last star.
        } else if is("tool-star") {
            self.game.tool = Tool::Star;
        } else if is("tool-dot") {
            self.game.tool = Tool::Dot;
        } else if is("auto-dots") {
            self.game.dotting = !self.game.dotting;
            if self.game.dotting && self.game.position.stars == 0 {
                self.notice = Some("Dots will follow the next star.".into());
            }
        } else if is("shading") {
            self.game.plain = !self.game.plain;
        } else if is("step") {
            self.ask_for_step();
        } else if is("checking") {
            self.game.checking = !self.game.checking;
        } else if let Some(cell) =
            (0..self.puzzle().squares()).find(|&cell| is(&draw::cell_name(cell)))
        {
            let position = &self.game.position;
            let shown = self.game.dotted(&self.puzzles) & !position.dots;
            if self.game.tool == Tool::Dot && game::holds(shown, cell) {
                // A dot here would change nothing that can be seen.
                self.notice = Some("A star rules this square out.".into());
            } else {
                self.game.mark(cell, &self.puzzles);
            }
        }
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
        } else if is("step-apply") {
            let (stars, dots) = if lesson.step.star {
                (lesson.step.target, 0)
            } else {
                (0, lesson.step.target)
            };
            self.game.apply(stars, dots, &self.puzzles);
            self.view = View::Play;
        }
    }

    /// Opens the list at the page holding the puzzle being played.
    fn open_list(&mut self, context: &Context) {
        self.side = self.puzzle().side;
        let length = self.sheet_plan(&context.metrics()).page_length();
        self.page = self.place_in_size(self.game.puzzle) / length;
        self.view = View::Puzzles;
    }

    fn list_action(&mut self, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        if let Some(side) = SIDES.into_iter().find(|&side| is(&view::side_name(side))) {
            self.side = side;
            self.page = 0;
        } else if let Some(puzzle) =
            (0..self.puzzles.len()).find(|&index| is(&draw::puzzle_name(index)))
        {
            self.game.open(puzzle, &self.puzzles);
            self.view = View::Play;
        }
    }

    /// Turns the page of whichever screen has pages. Returns false for a
    /// screen that has none, or at either end.
    fn turn(&mut self, context: &Context, forward: bool) -> bool {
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

impl KoboApp for App {
    fn on_start(&mut self, context: &mut Context) {
        context.store().load(saved::KEY);
        self.show(context);
    }
    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key != saved::KEY || self.loaded {
            return;
        }
        match result {
            StoreResult::Loaded {
                value: Some(bytes), ..
            } => match saved::decode(&bytes, &self.puzzles) {
                Ok(game) => {
                    self.game = game;
                    self.draft = Draft::restored(bytes, saved::LIMIT).expect("validated record");
                    self.loaded = true;
                    self.load_error = None;
                }
                Err(error) => {
                    self.load_error = Some(error.to_string());
                    self.set_aside.hold(bytes);
                }
            },
            StoreResult::Loaded { value: None, .. } => {
                self.loaded = true;
                self.load_error = None;
                self.save(context);
            }
            _ => self.load_error = Some("Storage could not be read.".into()),
        }
        self.show(context);
    }
    fn on_store(&mut self, context: &mut Context, result: StoreResult) {
        if self.set_aside.on_keys(context, saved::KEY, result) {
            self.show(context);
        }
    }
    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if let Some(kept) = self.set_aside.on_save(key, &result) {
            // With the unreadable game copied, the fresh one is written at
            // once, so reopening finds it rather than the same failure.
            if kept {
                self.loaded = true;
                self.load_error = None;
                self.save(context);
            }
            self.show(context);
            return;
        }
        if key != saved::KEY {
            return;
        }
        let Some(revision) = self.active.take() else {
            return;
        };
        let failed = self.save_failed();
        self.draft.finish(
            revision,
            if matches!(result, StoreResult::Saved { .. }) {
                Ok(())
            } else {
                Err("Storage could not be written.".into())
            },
        );
        self.pump(context);
        // A save that went through changes nothing the player can see, and
        // drawing the same board again would cost the panel a second update
        // for every tap.
        if failed != self.save_failed() {
            self.show(context);
        }
    }
    fn on_background(&mut self, context: &mut Context) {
        self.pump(context);
    }
    /// The runtime may have let the pictures go while another app was in
    /// front, so they are handed over again.
    fn on_foreground(&mut self, context: &mut Context) {
        self.held = Held::default();
        self.show(context);
    }
    fn on_page_turn(&mut self, context: &mut Context, forward: bool) {
        if self.loaded && self.turn(context, forward) {
            self.show(context);
        }
    }
    fn can_suspend(&self) -> bool {
        !self.loaded || matches!(self.draft.status(), Status::Saved)
    }
    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        if !self.loaded {
            if self.set_aside.action(context, action) {
                self.show(context);
            } else if is("retry-load") && !self.set_aside.busy() && self.load_error.take().is_some()
            {
                self.set_aside.clear();
                context.store().load(saved::KEY);
                self.show(context);
            }
            return;
        }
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
            View::Puzzles | View::Help if is("page-next") || is("page-previous") => {
                self.turn(context, is("page-next"));
            }
            View::Puzzles => self.list_action(action),
            View::Help => {}
        }
        if self.view != View::Step {
            self.lesson = None;
        }
        if before != self.game {
            self.save(context);
        }
        self.show(context);
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run("starbattle", App::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("starbattle: {error}");
            ExitCode::FAILURE
        }
    }
}
