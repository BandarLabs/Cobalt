//! Sliding Blocks: clear the way for the black block, one slide at a time.
//!
//! The board is a picture this app draws, with a tap area over each block and
//! each empty square.
//! A tap changes the picture at most once and moves a block straight to its
//! new place, because a slide shown on the way there would cost the panel
//! several updates to say what one says.
mod art;
mod canvas;
mod fit;
mod game;
mod lettering;
mod puzzles;
mod recover;
mod saved;
mod sheet;
#[cfg(test)]
mod tests;
mod wood;

use art::{BoardArt, Plan, SheetArt};
use game::{Game, LONGEST};
use kobo_sdk::game::{self as chrome, Menu, Tap};
use kobo_sdk::{
    action_id, ActionId, BannerLevel, Context, DisplayMetrics, KoboApp, PictureHandle, Screen,
    ScreenBuilder, StoreResult, TilePicture,
};
use kobo_state::draft::{Draft, Status};
use puzzles::{Board, Grade, Puzzle, CELLS, EXIT_ROW, SIDE};
use sheet::{Entry, Progress, SheetPlan};
use std::cell::Cell;
use std::process::ExitCode;
use wood::Workshop;

const TITLE: &str = "Sliding Blocks";
const BOARD: PictureHandle = PictureHandle(1);
const SHEET: PictureHandle = PictureHandle(2);
/// Taller than any panel, so that the picture is held to the room there is.
const ANY_HEIGHT_MM: u16 = 1_000;

const GOAL: &str = "Slide the blocks apart to let the black one out.";
const CHOSEN: &str = "Tap a dot to slide the block there, or the block to let go.";
const NO_ROOM: &str = "That block has no room to move.";
const NO_REACH: &str = "No block can reach that square.";
const TWO_REACH: &str = "More than one block can reach that square. Tap the one to send.";
const RESTARTED: &str = "Every block is back. Undo returns to where you were.";
const TOO_LONG: &str = "This is as many moves as one puzzle can keep. Restart to go on.";
const NOT_SAVED: &str = "The last moves are not saved.";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum View {
    #[default]
    Play,
    List,
    Rules,
}

/// The room for the board, and what it was worked out for.
type BoardRoom = (DisplayMetrics, [bool; 2], i32);

struct Blocks {
    puzzles: Vec<Puzzle>,
    game: Game,
    view: View,
    menu: Menu,
    /// The block in hand.
    chosen: Option<usize>,
    /// The one place a shown move sends it, until the next tap.
    shown: Option<usize>,
    /// The square last tapped that more than one block can reach, with each
    /// of them and where it would have to go.
    rivals: Option<(usize, Vec<(usize, usize)>)>,
    notice: Option<String>,
    grade: Grade,
    page: usize,
    rules_page: usize,
    draft: Draft,
    active: Option<u64>,
    loaded: bool,
    load_error: Option<String>,
    set_aside: recover::SetAside,
    /// What the runtime is already holding, so that a tap which changes
    /// nothing hands over nothing.
    board_held: Option<BoardArt>,
    sheet_held: Option<SheetArt>,
    workshop: Workshop,
    room: Cell<Option<BoardRoom>>,
}

impl Default for Blocks {
    fn default() -> Self {
        let puzzles = puzzles::pack();
        Self {
            game: Game::new(0, &puzzles),
            puzzles,
            view: View::Play,
            menu: Menu::default(),
            chosen: None,
            shown: None,
            rivals: None,
            notice: None,
            grade: Grade::Easy,
            page: 0,
            rules_page: 0,
            draft: Draft::restored(Vec::new(), saved::LIMIT).expect("bounded empty draft"),
            active: None,
            loaded: false,
            load_error: None,
            set_aside: recover::SetAside::default(),
            board_held: None,
            sheet_held: None,
            workshop: Workshop::default(),
            room: Cell::new(None),
        }
    }
}

fn counted(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

fn puzzle_name(index: usize) -> String {
    format!("puzzle-{index}")
}

fn grade_name(grade: Grade) -> String {
    format!("grade-{}", grade.key())
}

impl Blocks {
    fn save(&mut self, context: &mut Context) {
        let bytes =
            saved::encode(&self.game, &self.puzzles).expect("a bounded game fits its record");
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

    /// The line under the board. It is empty while there is nothing to say,
    /// because a line that never changes is one nobody reads when it does.
    fn line(&self) -> String {
        if let Some(notice) = &self.notice {
            return notice.clone();
        }
        if self.game.board.is_out() {
            return out_line(
                self.game.play.moves(),
                self.game.play.hints,
                self.puzzle().fewest,
            );
        }
        if self.chosen.is_some() {
            CHOSEN.to_owned()
        } else if self.game.play.slides.is_empty() {
            GOAL.to_owned()
        } else {
            String::new()
        }
    }

    /// How many puzzles of a grade are solved, and how many it has.
    fn solved_in(&self, grade: Grade) -> (usize, usize) {
        let graded = || (0..self.puzzles.len()).filter(|&at| self.puzzles[at].grade == grade);
        (
            graded()
                .filter(|at| self.game.solved.contains_key(at))
                .count(),
            graded().count(),
        )
    }

    fn score(&self) -> String {
        format!(
            "Moves {} · Fewest {}",
            self.game.play.moves(),
            self.puzzle().fewest
        )
    }

    fn play_screen(&self, picture: TilePicture, plan: Option<Plan>, line: &str) -> Screen {
        let out = self.game.board.is_out();
        let mut screen = ScreenBuilder::new("slidingblocks").game_top_bar(
            TITLE,
            self.menu,
            [("restart", "Restart puzzle")],
        );
        if self.save_failed() {
            screen = screen
                .banner(BannerLevel::Error, NOT_SAVED)
                .banner_action("retry-save", "Retry saving");
        }
        screen = if out {
            // The last slide turns the page into the end of the puzzle: what
            // was done over the board it was done on.
            let grade = self.puzzle().grade;
            let (solved, all) = self.solved_in(grade);
            screen
                .heading(format!(
                    "Out in {}",
                    counted(self.game.play.moves(), "move", "moves")
                ))
                .section_with_value(
                    self.puzzle().name(),
                    format!("{solved} of {all} {} solved", grade.name()),
                )
        } else {
            screen.section_with_value(self.puzzle().name(), self.score())
        };
        screen = screen.unframed_picture(picture, ANY_HEIGHT_MM);
        if let Some(plan) = plan {
            screen = screen.picture_links(plan.links(&self.game.board));
        }
        if !line.is_empty() {
            screen = screen.secondary(line);
        }
        let actions = if out {
            [("puzzles", "Puzzles"), ("next", "Next puzzle")]
        } else {
            [("show-move", "Show a move"), ("puzzles", "Puzzles")]
        };
        screen.game_actions(true, actions).build()
    }

    /// The board at the size it has on this panel. It is measured once and
    /// kept, because every tap asks and the answer changes only with the
    /// panel, the text size and what is over the board.
    fn board_plan(&self, context: &Context) -> Plan {
        let metrics = context.metrics();
        let shape = [self.save_failed(), self.game.board.is_out()];
        if let Some((known, over, room)) = self.room.get() {
            if known == metrics && over == shape {
                return Plan::within(room);
            }
        }
        // The longest thing the line can say, so no message moves the board.
        let longest = [GOAL, CHOSEN, TWO_REACH, TOO_LONG]
            .map(str::to_owned)
            .into_iter()
            .chain([out_line(100, 100, 45)])
            .chain(Gain::ALL.map(|gain| gain.line(44)))
            .max_by_key(|line| line.chars().count())
            .unwrap_or_default();
        let (width, height) = fit::room(&metrics, |picture, line| {
            self.play_screen(picture, None, if line { &longest } else { "" })
        });
        let room = width.min(height);
        self.room.set(Some((metrics, shape, room)));
        Plan::within(room)
    }

    fn board_art(&self, context: &Context) -> BoardArt {
        let board = &self.game.board;
        let dots = match (self.chosen, self.shown, &self.rivals) {
            (Some(block), Some(place), _) => vec![board.landing(block, place)],
            (Some(block), None, _) => board
                .places(block)
                .into_iter()
                .map(|place| board.landing(block, place))
                .collect(),
            (None, _, Some((cell, _))) => vec![*cell],
            _ => Vec::new(),
        };
        let rivals = self.rivals.iter().flat_map(|(_, blocks)| blocks);
        let held = self.chosen.into_iter();
        BoardArt {
            plan: self.board_plan(context),
            board: self.game.board.clone(),
            held: held.chain(rivals.map(|(block, _)| *block)).collect(),
            dots,
        }
    }

    /// The puzzles of the grade being looked at, by their place in the pack.
    fn graded(&self) -> Vec<usize> {
        (0..self.puzzles.len())
            .filter(|&index| self.puzzles[index].grade == self.grade)
            .collect()
    }

    fn sheet_plan(&self, context: &Context) -> SheetPlan {
        let metrics = context.metrics();
        let room = fit::room(&metrics, |picture, _| {
            self.list_screen(picture, Vec::new(), (0, 2))
        });
        SheetPlan::within(room, &metrics, 150, 1)
    }

    /// The puzzles on the page of the list being looked at, and which page of
    /// how many it is.
    fn listed(&self, plan: SheetPlan) -> (Vec<usize>, (usize, usize)) {
        let graded = self.graded();
        let pages = graded.len().div_ceil(plan.page_length()).max(1);
        let page = self.page.min(pages - 1);
        let listed = graded
            .into_iter()
            .skip(page * plan.page_length())
            .take(plan.page_length())
            .collect();
        (listed, (page, pages))
    }

    fn sheet_art(&self, context: &Context) -> SheetArt {
        let plan = self.sheet_plan(context);
        let (listed, _) = self.listed(plan);
        SheetArt {
            plan,
            entries: listed.into_iter().map(|index| self.entry(index)).collect(),
        }
    }

    /// One puzzle in the list, drawn as it was left.
    fn entry(&self, index: usize) -> (Board, Entry) {
        let puzzle = &self.puzzles[index];
        let (board, begun) = self.game.standing(index, &self.puzzles);
        let (progress, fact) = match self.game.solved.get(&index) {
            _ if begun => (Progress::Started, "Started".to_owned()),
            Some(Some(moves)) => (Progress::Solved, format!("Solved in {moves}")),
            Some(None) => (Progress::Solved, "Solved".to_owned()),
            None => (Progress::Untouched, counted(puzzle.fewest, "move", "moves")),
        };
        let entry = Entry {
            title: puzzle.number.to_string(),
            facts: vec![fact],
            progress,
            current: index == self.game.puzzle,
        };
        (board, entry)
    }

    fn list_screen(
        &self,
        picture: TilePicture,
        links: Vec<kobo_sdk::PictureLink>,
        (page, pages): (usize, usize),
    ) -> Screen {
        let (solved, all) = self.solved_in(self.grade);
        let chosen = Grade::ALL
            .iter()
            .position(|grade| *grade == self.grade)
            .unwrap_or(0);
        let screen = ScreenBuilder::new("slidingblocks-list")
            .top_bar("Puzzles")
            .owns_back(true)
            .segmented(
                chosen,
                Grade::ALL.map(|grade| (grade_name(grade), grade.name())),
            )
            .section_with_value("Fewest moves first", format!("{solved} of {all} solved"))
            .unframed_picture(picture, ANY_HEIGHT_MM)
            .picture_links(links);
        paged(screen, page, pages).build()
    }

    fn rules_pages(&self, context: &Context) -> Vec<Vec<String>> {
        let each = self.puzzles.len() / Grade::ALL.len();
        context.paginate(
            &format!(
                "Get the black block out through the gap on the right. Blocks slide along their own length, never sideways, and never over another block.

Tap a block. Dots mark the squares its leading end can reach. Tap a dot and the block goes there. A block with only one place to go moves at once, and an empty square that only one block can reach brings that block to it. If more than one can, tap the one to send.

One block sliding any distance is one move. If the same block slides twice in a row, that is still one move. Fewest is the smallest number of moves there is, worked out by trying every position.

Undo takes back one slide at a time, all the way to the start, even after the app has been closed. It also takes back a restart, until you leave the puzzle.

Show a move frames a block and marks where it goes on a shortest way out from where you are. It also says how many moves are left and what the slide is for. A puzzle solved with a move shown is ticked but does not count as your best, unless you restart it first.

There are {each} puzzles each at Easy, Medium, Hard and Expert, in order of the fewest moves. Your place is kept in the last {} you left unfinished.",
                game::PARKED
            ),
            true,
        )
    }

    fn rules_screen(&self, context: &Context) -> Screen {
        let pages = self.rules_pages(context);
        let page = self.rules_page.min(pages.len().saturating_sub(1));
        let screen = ScreenBuilder::new("slidingblocks-rules")
            .top_bar(chrome::RULES_LABEL)
            .owns_back(true);
        let screen = pages[page].iter().fold(screen, ScreenBuilder::text);
        paged(screen, page, pages.len()).build()
    }

    fn screen(&self, context: &Context) -> Screen {
        if !self.loaded {
            let head = || ScreenBuilder::new("slidingblocks").top_bar(TITLE);
            return match &self.load_error {
                Some(error) => self.set_aside.screen(
                    head,
                    &context.metrics(),
                    error,
                    &recover::Wording {
                        title: "Cannot open your puzzles",
                        kept: "What was saved has been kept.",
                        explain: "What was saved stays on the Kobo as a separate copy, and Sliding Blocks starts again with nothing solved.",
                    },
                ),
                None => head().text("Opening your puzzle…").build(),
            };
        }
        match self.view {
            View::Play => {
                let plan = self.board_plan(context);
                let side = u32::try_from(plan.side()).unwrap_or(0);
                self.play_screen(
                    TilePicture::new(BOARD, side, side),
                    Some(plan),
                    &self.line(),
                )
            }
            View::List => {
                let plan = self.sheet_plan(context);
                let (listed, at) = self.listed(plan);
                let (width, height) = plan.size();
                self.list_screen(
                    TilePicture::new(
                        SHEET,
                        u32::try_from(width).unwrap_or(0),
                        u32::try_from(height).unwrap_or(0),
                    ),
                    plan.links(listed.len(), |place| puzzle_name(listed[place])),
                    at,
                )
            }
            View::Rules => self.rules_screen(context),
        }
    }

    /// Hands over the picture if it has changed, then the screen it is on.
    fn show(&mut self, context: &mut Context) {
        if self.loaded && self.view == View::Play {
            let art = self.board_art(context);
            if self.board_held.as_ref() != Some(&art) {
                let (width, height, pixels) = art.draw(&mut self.workshop).into_picture();
                context.put_picture(BOARD, width, height, pixels);
                self.board_held = Some(art);
            }
        }
        if self.loaded && self.view == View::List {
            let art = self.sheet_art(context);
            if self.sheet_held.as_ref() != Some(&art) {
                let (width, height, pixels) = art.draw().into_picture();
                context.put_picture(SHEET, width, height, pixels);
                self.sheet_held = Some(art);
            }
        }
        context.set_screen(self.screen(context));
    }

    /// Opens the list at the page holding the puzzle being played.
    fn open_list(&mut self, context: &Context) {
        self.grade = self.puzzle().grade;
        let length = self.sheet_plan(context).page_length();
        self.page = (self.puzzle().number - 1) / length;
        self.view = View::List;
    }

    fn open_puzzle(&mut self, puzzle: usize) {
        self.game.open(puzzle, &self.puzzles);
        self.view = View::Play;
    }

    /// Finds the next move by searching every position there is from here.
    fn show_move(&mut self) {
        if self.game.board.is_out() {
            return;
        }
        let Some(way) = self.game.board.way_out() else {
            return;
        };
        if let Some(&(block, place)) = way.first() {
            let line = self.gain(block, place).line(way.len());
            self.notice = Some(line);
            self.chosen = Some(block);
            self.shown = Some(place);
            self.game.play.hints += 1;
        }
    }

    /// What a slide on the shortest way out is for.
    fn gain(&self, block: usize, place: usize) -> Gain {
        let crosses = |board: &Board| {
            let row = EXIT_ROW * SIDE..(EXIT_ROW + 1) * SIDE;
            board.blocks[block].cells().any(|cell| row.contains(&cell))
        };
        let mut after = self.game.board.clone();
        after.slide(block, place);
        if block == 0 {
            Gain::Leaves
        } else if crosses(&self.game.board) && !crosses(&after) {
            Gain::Clears
        } else {
            Gain::MakesRoom
        }
    }

    fn slide(&mut self, block: usize, place: usize) {
        if !self.game.slide(block, place) && self.game.play.slides.len() >= LONGEST {
            self.notice = Some(TOO_LONG.to_owned());
        }
    }

    /// A tap on a square: the block in hand goes there, or a block is picked
    /// up, or the only block that can reach it comes to it.
    fn square(&mut self, cell: usize, held: Option<usize>, rivals: &[(usize, usize)]) {
        if self.game.board.is_out() {
            return;
        }
        let tapped = self.game.board.occupant(cell);
        // Of the blocks that could answer the last tap, this is the one meant.
        if let Some(&(block, place)) = rivals.iter().find(|(block, _)| Some(*block) == tapped) {
            self.slide(block, place);
            return;
        }
        if let Some((block, place)) =
            held.and_then(|block| Some((block, self.game.board.target(block, cell)?)))
        {
            self.slide(block, place);
            return;
        }
        match tapped {
            Some(block) if held == Some(block) => {}
            Some(block) => match self.game.board.places(block).as_slice() {
                [] => self.notice = Some(NO_ROOM.to_owned()),
                [place] => self.slide(block, *place),
                _ => self.chosen = Some(block),
            },
            None => match self.game.board.reaching(cell).as_slice() {
                [] => self.notice = Some(NO_REACH.to_owned()),
                [(block, place)] => self.slide(*block, *place),
                blocks => {
                    self.rivals = Some((cell, blocks.to_vec()));
                    self.notice = Some(TWO_REACH.to_owned());
                }
            },
        }
    }

    fn play_action(&mut self, context: &mut Context, action: ActionId) {
        // Whatever was in hand is put down by the next tap, whatever it is.
        let (held, shown) = (self.chosen.take(), self.shown.take());
        let rivals = self.rivals.take();
        let is = |name: &str| action == action_id(name);
        match self.menu.read(action) {
            Some(Tap::Menu) => {
                (self.chosen, self.shown, self.rivals) = (held, shown, rivals);
            }
            Some(Tap::Undo) => {
                if !self.game.undo() {
                    self.notice = Some(chrome::NOTHING_TO_UNDO.to_owned());
                }
            }
            Some(Tap::Rules) => {
                self.rules_page = 0;
                self.view = View::Rules;
            }
            Some(Tap::NewGame) => self.open_list(context),
            None if is("next") => self.open_puzzle(self.game.next(&self.puzzles)),
            None if is("puzzles") => self.open_list(context),
            None if is("restart") => {
                if self.game.play.slides.is_empty() {
                    self.notice = Some("Nothing has moved yet.".to_owned());
                } else {
                    self.game.restart(&self.puzzles);
                    self.notice = Some(RESTARTED.to_owned());
                }
            }
            None if is("show-move") => self.show_move(),
            None if is("retry-save") => {
                self.draft.retry();
                self.pump(context);
            }
            None => {
                if let Some(cell) = (0..CELLS).find(|&cell| is(&art::cell_name(cell))) {
                    let rivals = rivals.map(|(_, blocks)| blocks).unwrap_or_default();
                    self.square(cell, held, &rivals);
                }
            }
        }
    }

    fn list_action(&mut self, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        if action == ActionId::BACK {
            self.view = View::Play;
        } else if let Some(grade) = Grade::ALL.into_iter().find(|&g| is(&grade_name(g))) {
            self.grade = grade;
            self.page = 0;
        } else if let Some(index) = (0..self.puzzles.len()).find(|&i| is(&puzzle_name(i))) {
            self.open_puzzle(index);
        }
    }

    /// Turns the page of whichever screen has pages. Returns false for a
    /// screen that has none, or at either end.
    fn turn(&mut self, context: &Context, forward: bool) -> bool {
        let (page, pages) = match self.view {
            View::List => self.listed(self.sheet_plan(context)).1,
            View::Rules => (self.rules_page, self.rules_pages(context).len()),
            View::Play => return false,
        };
        let turned = if forward {
            (page + 1).min(pages.saturating_sub(1))
        } else {
            page.saturating_sub(1)
        };
        if self.view == View::List {
            self.page = turned;
        } else {
            self.rules_page = turned;
        }
        turned != page
    }
}

/// What a shown move does for the way out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Gain {
    Leaves,
    Clears,
    MakesRoom,
}

impl Gain {
    const ALL: [Self; 3] = [Self::Leaves, Self::Clears, Self::MakesRoom];

    /// The move put into words, with how many are left counting it.
    fn line(self, left: usize) -> String {
        let left = counted(left, "move", "moves");
        match self {
            Self::Leaves => format!("{left} to go. Slide the black block to the dot."),
            Self::Clears => format!("{left} to go. The lit block clears the black one's row."),
            Self::MakesRoom => format!("{left} to go. The lit block makes room for a later slide."),
        }
    }
}

/// What is said under a finished board, whose heading already has the moves.
fn out_line(moves: usize, hints: usize, fewest: usize) -> String {
    if hints > 0 {
        let shown = counted(hints, "move was shown", "moves were shown");
        format!("{shown}. The fewest is {fewest}.")
    } else if moves <= fewest {
        "That is the fewest there is.".to_owned()
    } else {
        format!("The fewest is {fewest}.")
    }
}

/// The arrows and which page this is, when there is more than one.
fn paged(screen: ScreenBuilder, page: usize, pages: usize) -> ScreenBuilder {
    if pages < 2 {
        return screen;
    }
    screen
        .page_turns("page-previous", "page-next")
        .page_position(
            u16::try_from(page + 1).unwrap_or(u16::MAX),
            u16::try_from(pages).unwrap_or(u16::MAX),
        )
}

impl KoboApp for Blocks {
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
            // With the unreadable record copied, a fresh one is written at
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
        if let Some(revision) = self.active.take() {
            let outcome = if matches!(result, StoreResult::Saved { .. }) {
                Ok(())
            } else {
                Err("Storage could not be written.".into())
            };
            self.draft.finish(revision, outcome);
            self.pump(context);
            self.show(context);
        }
    }

    fn on_background(&mut self, context: &mut Context) {
        self.pump(context);
    }

    /// The runtime may have let the pictures go while another app was in
    /// front, so they are handed over again.
    fn on_foreground(&mut self, context: &mut Context) {
        self.board_held = None;
        self.sheet_held = None;
        self.show(context);
    }

    fn can_suspend(&self) -> bool {
        !self.loaded || matches!(self.draft.status(), Status::Saved)
    }

    fn on_page_turn(&mut self, context: &mut Context, forward: bool) {
        if self.loaded && self.turn(context, forward) {
            self.show(context);
        }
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
            View::Play => self.play_action(context, action),
            View::List | View::Rules if is("page-next") || is("page-previous") => {
                self.turn(context, is("page-next"));
            }
            View::List => self.list_action(action),
            View::Rules => {
                if action == ActionId::BACK {
                    self.view = View::Play;
                }
            }
        }
        if before != self.game {
            self.save(context);
        }
        self.show(context);
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run("slidingblocks", Blocks::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kobo-slidingblocks: {error}");
            ExitCode::FAILURE
        }
    }
}
