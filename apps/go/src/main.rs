//! Go: a board for two people or against the computer, a course in the rules,
//! problems, old games and the reader's own game records.
//!
//! The board is a picture, because nineteen lines have more points than a
//! screen may have buttons. Long work, which is the computer's search and the
//! guess at dead stones, runs a slice at a time between callbacks.

mod books;
mod cover;
mod draw;
mod lessons;
mod letters;
mod library;
mod masters;
mod pages;
mod patterns;
mod playout;
mod problems;
mod progress;
mod reading;
mod rules;
mod screens;
mod sgf;
mod stone;
mod study;
mod table;
mod thinker;
mod viewer;

#[cfg(test)]
mod tests;

use std::process::ExitCode;
use std::time::{Duration, Instant};

use kobo_sdk::game::{Menu, Tap};
use kobo_sdk::prelude::*;
use kobo_sdk::{Orientation, Task, TaskId, TaskOutcome, TilePicture};

use books::{Old, Trying};
use draw::{Kit, Marks, Sheet};
use lessons::Pupil;
use library::Library;
use problems::{Attempt, Problem, Set};
use progress::{Place, Progress};
use reading::Survey;
use rules::{Board, Counting, Move, Stone};
use table::{Ending, Opponent, Setup, Stage, Table, SIZES};
use thinker::{Answer, Level, Thinker, Undertaker};
use viewer::Viewer;

const GAME: &str = "go-game-v1";
/// How long one slice of thinking may keep a tap waiting.
const SLICE: Duration = Duration::from_millis(120);
/// The longest it thinks before it shows somebody a move.
const LONGEST_ADVICE: Duration = Duration::from_secs(8);

/// The page being shown.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Page {
    /// Nothing is known yet of what was kept.
    Opening,
    Home,
    Setup,
    Game,
    Rules,
    Sets,
    List(Set),
    Problem,
    /// A problem from one of the old books.
    Old,
    Lessons,
    Lesson,
    Masters,
    Records,
    /// Choosing among several games in one file.
    Games,
    Record,
    Comment,
    GoTo,
    /// Who was ahead, move by move.
    Graph,
}

/// A question that has to be answered before anything else.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Asking {
    GiveUp,
    RemoveRecord,
}

/// The board as it was last sent, so that it is sent again only when it has
/// changed.
struct Drawn {
    sheet: Sheet,
    board: Board,
    marks: Marks,
    picture: TilePicture,
}

#[allow(
    clippy::struct_excessive_bools,
    reason = "each says one thing about one of the two saved files"
)]
struct App {
    page: Page,
    /// Where Rules goes back to.
    behind: Page,
    menu: Menu,
    asking: Option<Asking>,
    /// Which page of a list or a text is showing, from nought.
    leaf: usize,
    /// One line in place of the status, until the next tap.
    note: Option<String>,

    table: Option<Table>,
    setup: Setup,
    /// A stone offered and not yet played.
    ghost: Option<usize>,
    thinker: Option<Thinker>,
    thought: Duration,
    undertaker: Option<Undertaker>,
    slice: Option<TaskId>,

    problems: Vec<Problem>,
    attempt: Option<Attempt>,

    library: Library,
    viewer: Option<Viewer>,
    /// The place in a record to open at, once it has been read.
    reopen: Option<(usize, usize)>,

    progress: Progress,
    /// The progress kept could not be read, so nothing may be written over it.
    unread: bool,
    game_read: bool,
    progress_read: bool,
    game_unsaved: bool,
    progress_unsaved: bool,

    /// Set while the thinking is for the owner and not for the computer.
    advising: bool,
    /// The move somebody asked to be shown.
    advice: Option<usize>,
    /// Set while the random games are for a guess at the score.
    guessing: bool,
    /// Whose each point looks like becoming, when asked.
    guess: Option<Vec<Option<Stone>>>,

    old: Vec<Old>,
    trying: Option<Trying>,
    pupil: Option<Pupil>,
    survey: Option<Survey>,

    drawn: Option<Drawn>,
    /// The picture a page is made of when it is not a board, and what it was
    /// drawn from.
    composed: Option<(String, TilePicture, Vec<cover::Part>)>,
    kit: Kit,
    arrows: Option<TilePicture>,
}

impl App {
    fn new() -> Self {
        Self {
            page: Page::Opening,
            behind: Page::Home,
            menu: Menu::default(),
            asking: None,
            leaf: 0,
            note: None,
            table: None,
            setup: Setup::default(),
            ghost: None,
            thinker: None,
            thought: Duration::ZERO,
            undertaker: None,
            slice: None,
            problems: problems::all(),
            attempt: None,
            library: Library::default(),
            viewer: None,
            reopen: None,
            progress: Progress::default(),
            unread: false,
            game_read: false,
            progress_read: false,
            game_unsaved: false,
            progress_unsaved: false,
            advising: false,
            advice: None,
            guessing: false,
            guess: None,
            old: books::all(),
            trying: None,
            pupil: None,
            survey: None,
            drawn: None,
            composed: None,
            kit: Kit::new(),
            arrows: None,
        }
    }

    // Keeping things.

    pub fn save_game(&mut self, context: &mut Context) {
        if let Some(table) = &self.table {
            context.store().save(GAME, table.encode());
        }
    }

    pub fn save_progress(&mut self, context: &mut Context) {
        // Writing now would put an empty list over the one that could not be
        // read, and every solved problem would be gone.
        if !self.unread {
            context.store().save(progress::KEY, self.progress.encode());
        }
    }

    pub fn come_to(&mut self, context: &mut Context, page: Page) {
        self.page = page;
        self.leaf = 0;
        self.ghost = None;
        self.note = None;
        self.clear_help();
        self.menu.close();
        if page != Page::Game {
            self.stop_thinking(context);
        }
        let place = match page {
            Page::Game => Place::Game,
            Page::Problem | Page::Old => Place::Problem,
            Page::Record | Page::Comment | Page::GoTo | Page::Graph => Place::Record,
            Page::Lesson => Place::Lesson,
            _ => Place::Home,
        };
        if self.progress.place != place {
            self.progress.place = place;
            self.save_progress(context);
        }
    }

    /// Goes back to where the owner left off, once everything is read.
    fn settle(&mut self, context: &mut Context) {
        if self.page != Page::Opening || !self.game_read || !self.progress_read {
            return;
        }
        self.page = Page::Home;
        match self.progress.place {
            Place::Game if self.table.is_some() => self.page = Page::Game,
            Place::Problem => self.reopen_problem(),
            Place::Lesson => {
                self.pupil = Some(Pupil::new(self.progress.lesson));
                self.page = Page::Lesson;
            }
            Place::Record => {
                if let Some((file, game, node)) = self.progress.record.clone() {
                    self.reopen = Some((game, node));
                    self.open_record(context, &file);
                }
            }
            _ => {}
        }
        self.think_if_due(context);
        context.store().load(library::LIST);
    }

    // Thinking.

    fn stop_thinking(&mut self, context: &mut Context) {
        self.thinker = None;
        self.undertaker = None;
        self.advising = false;
        self.guessing = false;
        if let Some(task) = self.slice.take() {
            context.cancel(task);
        }
    }

    fn seed() -> u64 {
        // Nothing is drawn from this but the computer's random games, so a
        // reader that cannot give a number only sees it think the same way
        // twice.
        kobo_sdk::entropy::SystemEntropy::open()
            .ok()
            .and_then(|mut source| kobo_sdk::entropy::Entropy::next_u64(&mut source).ok())
            .unwrap_or(0x5eed)
    }

    fn think_if_due(&mut self, context: &mut Context) {
        if self.page == Page::Graph {
            let more = self.survey.as_ref().is_some_and(|survey| !survey.done());
            if more && self.slice.is_none() {
                self.next_slice(context);
            }
            return;
        }
        if self.page != Page::Game {
            return;
        }
        if self.thinker.is_some() || self.undertaker.is_some() {
            // The reader can be too busy to take a request for more time.
            // The next tap asks again.
            if self.slice.is_none() {
                self.next_slice(context);
            }
            return;
        }
        let Some(table) = self.table.as_ref().filter(|table| table.computers_turn()) else {
            return;
        };
        self.thinker = Some(Thinker::new(
            &table.game,
            table.komi_halves,
            table.level,
            Self::seed(),
        ));
        self.thought = Duration::ZERO;
        self.next_slice(context);
    }

    fn next_slice(&mut self, context: &mut Context) {
        self.slice = context.spawn(Task::Sleep { seconds: 0 });
    }

    /// Thinks until the slice is used up, and says whether there is more.
    fn think(&mut self) -> bool {
        let started = Instant::now();
        let level = self.table.as_ref().map_or(Level::Easy, |table| table.level);
        let longest = if self.advising {
            LONGEST_ADVICE
        } else {
            Duration::from_secs(level.seconds())
        };
        if let (Page::Graph, Some(survey)) = (self.page, &mut self.survey) {
            while !survey.done() && started.elapsed() < SLICE {
                survey.look();
            }
            return !survey.done();
        }
        if let Some(thinker) = &mut self.thinker {
            while !thinker.done() && started.elapsed() < SLICE {
                thinker.think(2);
            }
            self.thought += started.elapsed();
            return !thinker.done() && self.thought < longest;
        }
        if let Some(undertaker) = &mut self.undertaker {
            while !undertaker.done() && started.elapsed() < SLICE {
                undertaker.think(1);
            }
            return !undertaker.done();
        }
        false
    }

    fn slice_over(&mut self, context: &mut Context) {
        if self.think() {
            self.next_slice(context);
            return;
        }
        if let Some(thinker) = self.thinker.take() {
            if std::mem::take(&mut self.advising) {
                self.advised(&thinker);
            } else {
                self.computer_plays(context, thinker.answer());
            }
        } else if let Some(undertaker) = self.undertaker.take() {
            if std::mem::take(&mut self.guessing) {
                self.guessed(&undertaker);
                self.show(context);
                return;
            }
            if let Some(table) = &mut self.table {
                if table.stage == Stage::Counting {
                    table.dead = undertaker.dead(table.game.board());
                }
            }
            self.save_game(context);
        }
        self.show(context);
    }

    /// Starts looking for a move to show the owner, or for who is ahead.
    fn ask_for_help(&mut self, context: &mut Context, advice: bool) {
        self.ghost = None;
        self.clear_help();
        let Some(table) = self.table.as_ref() else {
            return;
        };
        if table.stage != Stage::Playing || table.computers_turn() || self.slice.is_some() {
            return;
        }
        if advice {
            // As careful as it can be, however easy an opponent it is.
            let level = Level::Hard;
            let komi = table.komi_halves;
            self.thinker = Some(Thinker::new(&table.game, komi, level, Self::seed()));
            self.thought = Duration::ZERO;
            self.advising = true;
        } else {
            self.undertaker = Some(Undertaker::new(&table.game, Self::seed()));
            self.guessing = true;
        }
        self.next_slice(context);
    }

    fn advised(&mut self, thinker: &Thinker) {
        self.advice = thinker.advice();
        let lines = self
            .table
            .as_ref()
            .map_or(rules::MAX_LINES, |table| table.game.board().lines());
        self.note = Some(match self.advice {
            Some(point) => format!("Try {}", draw::name(point, lines)),
            None => "Nothing to gain. Pass".to_owned(),
        });
    }

    fn guessed(&mut self, undertaker: &Undertaker) {
        let Some(table) = &self.table else { return };
        let (owners, lead) = undertaker.estimate(table.komi_halves);
        self.guess = Some(owners);
        self.note = Some(pages::ahead(lead));
    }

    /// Puts away what was shown because somebody asked.
    fn clear_help(&mut self) {
        self.advice = None;
        self.guess = None;
    }

    fn computer_plays(&mut self, context: &mut Context, answer: Answer) {
        let Some(table) = self.table.as_mut().filter(|table| table.computers_turn()) else {
            return;
        };
        let choice = match answer {
            Answer::Resign => {
                table.stage = Stage::Over(Ending::Resigned(table.game.turn()));
                self.save_game(context);
                return;
            }
            Answer::Play(point) => Move::Play(point),
            Answer::Pass => Move::Pass,
        };
        if table.play(choice).is_err() {
            // The search asked the rules first, so this cannot come up; if it
            // did, passing is always allowed.
            let _ = table.play(Move::Pass);
        }
        self.after_move(context);
    }

    /// Everything that follows a move by either side.
    fn after_move(&mut self, context: &mut Context) {
        self.ghost = None;
        self.note = None;
        let mut settling = None;
        if let Some(table) = &self.table {
            let mover = table.game.turn().other();
            let computer = table.opponent == Opponent::Computer && mover != table.side;
            let who = if computer { "Computer" } else { mover.name() };
            if table.stage == Stage::Counting {
                settling = Some(Undertaker::new(&table.game, Self::seed()));
            } else if table.game.moves().last() == Some(&Move::Pass) {
                self.note = Some(format!("{who} passed"));
            } else if table.game.last_capture() > 0 {
                let taken = table.game.last_capture();
                let stones = if taken == 1 { "stone" } else { "stones" };
                self.note = Some(format!("{who} took {taken} {stones}"));
            }
        }
        self.save_game(context);
        if settling.is_some() {
            self.undertaker = settling;
            self.next_slice(context);
        } else {
            self.think_if_due(context);
        }
    }

    // Playing.

    fn start_game(&mut self, context: &mut Context) {
        self.stop_thinking(context);
        self.table = Some(Table::new(self.setup));
        self.save_game(context);
        self.come_to(context, Page::Game);
        self.think_if_due(context);
    }

    fn play(&mut self, context: &mut Context, choice: Move) {
        let Some(table) = self.table.as_mut() else {
            return;
        };
        if table.stage != Stage::Playing || table.computers_turn() || self.advising || self.guessing
        {
            return;
        }
        match table.play(choice) {
            Ok(()) => self.after_move(context),
            Err(refusal) => {
                self.ghost = None;
                self.note = Some(refusal.words().to_owned());
            }
        }
    }

    /// A tap on a point of the board, on whichever page shows one.
    fn tap_point(&mut self, context: &mut Context, point: usize, steady: bool) {
        match self.page {
            Page::Game => self.tap_game(context, point, steady),
            Page::Problem | Page::Old => self.tap_problem(context, point, steady),
            Page::Lesson => self.tap_lesson(context, point),
            Page::Record => self.tap_record(context, point, steady),
            _ => {}
        }
    }

    fn tap_game(&mut self, context: &mut Context, point: usize, steady: bool) {
        let Some(table) = self.table.as_mut() else {
            return;
        };
        match table.stage {
            Stage::Counting if self.undertaker.is_none() => {
                if table.toggle_dead(point) {
                    self.save_game(context);
                }
            }
            Stage::Playing if !table.computers_turn() && !self.advising && !self.guessing => {
                let at_once = steady && !self.progress.confirm;
                if at_once || self.ghost == Some(point) {
                    self.play(context, Move::Play(point));
                    return;
                }
                match table.game.allows(point) {
                    Ok(()) => self.ghost = Some(point),
                    Err(refusal) => {
                        self.ghost = None;
                        self.note = Some(refusal.words().to_owned());
                    }
                }
            }
            _ => {}
        }
    }

    /// The colour of a stone on offer anywhere but in a game.
    fn ghost_colour(&self) -> Stone {
        match (self.page, &self.viewer, &self.trying) {
            (Page::Record, Some(viewer), _) => viewer.turn(),
            (Page::Old, _, Some(trying)) => trying.game.turn(),
            _ => Stone::Black,
        }
    }

    /// Whether a stone may be offered here, on the page being shown.
    fn may_offer(&self, point: usize) -> bool {
        match self.page {
            Page::Game => {
                let table = self.table.as_ref();
                table.is_some_and(|table| table.game.allows(point).is_ok())
            }
            Page::Record => {
                let viewer = self.viewer.as_ref();
                viewer.is_some_and(|viewer| viewer.allows(point))
            }
            _ => self.may_try(point),
        }
    }

    /// Moves the offered stone one point, past any stones in the way.
    fn nudge(&mut self, (across, down): (i32, i32)) {
        let Some(from) = self.ghost else { return };
        let lines = match (self.page, &self.table, &self.viewer) {
            (Page::Game, Some(table), _) => table.game.board().lines(),
            (Page::Record, _, Some(viewer)) => viewer.record().lines,
            _ => rules::MAX_LINES,
        };
        let step = |at: usize, by: i32| {
            i32::try_from(at)
                .ok()
                .and_then(|at| usize::try_from(at + by).ok())
                .filter(|at| *at < lines)
        };
        let (mut column, mut row) = (from % lines, from / lines);
        let mut found = None;
        while let (Some(x), Some(y)) = (step(column, across), step(row, down)) {
            (column, row) = (x, y);
            if self.may_offer(row * lines + column) {
                found = Some(row * lines + column);
                break;
            }
        }
        if found.is_some() {
            self.ghost = found;
        }
    }

    fn undo(&mut self, context: &mut Context) {
        match self.page {
            Page::Game => {
                self.stop_thinking(context);
                self.ghost = None;
                let undone = self.table.as_mut().is_some_and(Table::undo);
                if undone {
                    self.save_game(context);
                } else {
                    self.note = Some(kobo_sdk::game::NOTHING_TO_UNDO.to_owned());
                }
                self.think_if_due(context);
            }
            Page::Problem | Page::Old => self.undo_problem(context),
            _ => {}
        }
    }

    /// Goes back one page, or leaves the app from the first.
    fn back(&mut self, context: &mut Context) {
        if self.asking.take().is_some() {
            return;
        }
        if self.ghost.take().is_some() {
            return;
        }
        let page = match self.page {
            Page::Opening | Page::Home => {
                context.exit();
                return;
            }
            Page::Setup if self.behind == Page::Game => Page::Game,
            Page::Rules => self.behind,
            Page::Setup
            | Page::Game
            | Page::Sets
            | Page::Records
            | Page::Lessons
            | Page::Masters => Page::Home,
            Page::List(_) => Page::Sets,
            Page::Lesson => Page::Lessons,
            Page::Problem | Page::Old => self.list_behind(),
            Page::Games => Page::Records,
            Page::Record => self.shelf_behind(),
            Page::Comment | Page::GoTo | Page::Graph => Page::Record,
        };
        self.come_to(context, page);
        if let Page::List(set) = page {
            self.leaf = self.leaf_of(set);
        }
        self.think_if_due(context);
    }

    pub fn open_setup(&mut self, context: &mut Context) {
        self.behind = if self.page == Page::Game {
            Page::Game
        } else {
            Page::Home
        };
        if let Some(table) = &self.table {
            self.setup = table.setup();
        }
        self.come_to(context, Page::Setup);
    }

    fn act(&mut self, context: &mut Context, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        if self.asking.is_some() {
            if is("yes") {
                match self.asking.take() {
                    Some(Asking::GiveUp) => self.give_up(context),
                    Some(Asking::RemoveRecord) => self.remove_record(context),
                    None => {}
                }
            } else {
                self.asking = None;
            }
            return;
        }
        match self.page {
            Page::Opening | Page::Rules => {}
            Page::Home => {
                if is("continue") {
                    self.come_to(context, Page::Game);
                    self.think_if_due(context);
                } else if is("new") {
                    self.open_setup(context);
                } else if is("problems") {
                    self.come_to(context, Page::Sets);
                } else if is("learn") {
                    self.come_to(context, Page::Lessons);
                } else if is("masters") {
                    self.come_to(context, Page::Masters);
                } else if is("records") {
                    self.come_to(context, Page::Records);
                } else if is("rules") {
                    self.behind = Page::Home;
                    self.come_to(context, Page::Rules);
                } else if is("retry") {
                    self.save_game(context);
                    self.save_progress(context);
                }
            }
            Page::Setup => self.act_setup(context, action),
            Page::Game => self.act_game(context, action),
            Page::Sets
            | Page::List(_)
            | Page::Problem
            | Page::Old
            | Page::Lessons
            | Page::Lesson => self.act_study(context, action),
            Page::Masters
            | Page::Records
            | Page::Games
            | Page::Record
            | Page::Comment
            | Page::GoTo
            | Page::Graph => self.act_record(context, action),
        }
    }

    fn act_setup(&mut self, context: &mut Context, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        for lines in SIZES {
            if is(&format!("lines-{lines}")) {
                self.setup.choose_lines(lines);
            }
        }
        for level in Level::ALL {
            if is(level.action()) {
                self.setup.level = level;
            }
        }
        if is("area") {
            self.setup.choose_counting(Counting::Area);
        } else if is("territory") {
            self.setup.choose_counting(Counting::Territory);
        } else if is("komi-less") {
            self.setup.change_komi(false);
        } else if is("komi-more") {
            self.setup.change_komi(true);
        } else if is("computer") {
            self.setup.choose_opponent(Opponent::Computer);
        } else if is("person") {
            self.setup.choose_opponent(Opponent::Person);
        } else if is("black") {
            self.setup.side = Stone::Black;
        } else if is("white") {
            self.setup.side = Stone::White;
        } else if is("less") {
            self.setup.less_handicap();
        } else if is("more") {
            self.setup.more_handicap();
        } else if is("start") {
            self.start_game(context);
        }
    }

    fn act_game(&mut self, context: &mut Context, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        if is("pass") {
            self.play(context, Move::Pass);
        } else if is("play-here") {
            if let Some(point) = self.ghost {
                self.play(context, Move::Play(point));
            }
        } else if is("advice") {
            self.ask_for_help(context, true);
        } else if is("guess") {
            self.ask_for_help(context, false);
        } else if is("confirm") {
            self.progress.confirm = !self.progress.confirm;
            self.save_progress(context);
        } else if is("letters") {
            self.progress.bare = !self.progress.bare;
            self.save_progress(context);
        } else if is("give-up") {
            self.asking = Some(Asking::GiveUp);
        } else if is("play-on") {
            self.stop_thinking(context);
            if let Some(table) = &mut self.table {
                table.play_on();
            }
            self.save_game(context);
            self.think_if_due(context);
        } else if is("done") {
            if let Some(table) = &mut self.table {
                if table.stage == Stage::Counting && self.undertaker.is_none() {
                    table.stage = Stage::Over(Ending::Counted);
                }
            }
            self.save_game(context);
        } else if is("keep") {
            self.keep_game_record(context);
        } else if is("again") {
            if let Some(table) = &self.table {
                self.setup = table.setup();
                self.start_game(context);
            }
        } else if is("review") {
            self.review(context);
        }
    }
}

impl KoboApp for App {
    fn on_start(&mut self, context: &mut Context) {
        context.set_orientation(Orientation::Portrait);
        context.store().load(GAME);
        context.store().load(progress::KEY);
        self.show(context);
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        // A tap on the board arrives as a number of its own kind, and the name
        // of a button can work out to such a number too. The long lists are
        // where that happens, so it only means a tap where there is a board.
        let point = match self.page {
            Page::Game | Page::Problem | Page::Old | Page::Lesson | Page::Record | Page::Graph => {
                action.picture_point()
            }
            _ => None,
        };
        if let (Some((x, _)), Page::Graph) = (point, self.page) {
            self.tap_graph(context, x);
            self.show(context);
            return;
        }
        if let Some((x, y)) = point {
            let hit = self.drawn.as_ref().and_then(|drawn| {
                let steady = drawn.sheet.steady(&context.metrics());
                drawn.sheet.point_at(x, y).map(|point| (point, steady))
            });
            self.note = None;
            if !self.advising && !self.guessing {
                self.clear_help();
            }
            if let (Some((point, steady)), None) = (hit, self.asking) {
                self.tap_point(context, point, steady);
            }
            self.show(context);
            return;
        }
        self.note = None;
        if self.page == Page::Game {
            self.clear_help();
        }
        match self.menu.read(action) {
            Some(Tap::Menu) => {}
            Some(Tap::Undo) => self.undo(context),
            Some(Tap::Rules) => {
                self.behind = self.page;
                self.come_to(context, Page::Rules);
            }
            Some(Tap::NewGame) => self.open_setup(context),
            None if action == ActionId::BACK => self.back(context),
            None if action == action_id("page-on") => self.leaf += 1,
            None if action == action_id("page-back") => {
                self.leaf = self.leaf.saturating_sub(1);
            }
            None => {
                let nudge = (0..draw::ARROWS.len())
                    .find(|index| action == action_id(screens::NUDGES[*index]));
                match nudge {
                    Some(index) => self.nudge(draw::ARROWS[index]),
                    None => self.act(context, action),
                }
            }
        }
        self.think_if_due(context);
        self.show(context);
    }

    fn on_page_turn(&mut self, context: &mut Context, forward: bool) {
        if self.page == Page::Record {
            self.step_record(context, forward);
        } else if forward {
            self.leaf += 1;
        } else {
            self.leaf = self.leaf.saturating_sub(1);
        }
        self.show(context);
    }

    fn on_foreground(&mut self, context: &mut Context) {
        self.library.look(context);
        self.think_if_due(context);
        self.show(context);
    }

    fn on_background(&mut self, context: &mut Context) {
        // Thinking behind another app would slow it down for nothing. The
        // position is saved, so the search starts again on the way back. A
        // count of dead stones is short and is left to finish.
        if self.thinker.is_some() || self.page == Page::Graph {
            self.stop_thinking(context);
        }
    }

    fn on_resume(&mut self, context: &mut Context) {
        self.on_foreground(context);
    }

    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        if self.slice == Some(task) {
            self.slice = None;
            if outcome != TaskOutcome::Cancelled {
                self.slice_over(context);
            }
        }
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key == library::LIST {
            self.library.list_read(context, &result);
            if matches!(self.page, Page::Home | Page::Records) {
                self.show(context);
            }
            return;
        }
        let bytes = if let StoreResult::Loaded { value, .. } = result {
            value
        } else {
            if key == progress::KEY {
                self.unread = true;
            } else {
                self.note = Some("The saved game could not be read".to_owned());
            }
            None
        };
        match key {
            GAME => {
                self.game_read = true;
                if let Some(bytes) = bytes {
                    self.table = Table::decode(&bytes);
                    if self.table.is_none() {
                        self.note = Some("The saved game could not be read".to_owned());
                    }
                }
            }
            progress::KEY => {
                self.progress_read = true;
                if let Some(bytes) = bytes {
                    self.progress = Progress::decode(&bytes).unwrap_or_default();
                }
            }
            _ => return,
        }
        self.settle(context);
        if self.page != Page::Opening {
            self.show(context);
        }
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        let failed = !matches!(result, StoreResult::Saved { .. });
        if key == library::LIST {
            let news = self.library.list_saved(context, &result);
            self.library_news(context, news);
            return;
        }
        let unsaved = match key {
            GAME => &mut self.game_unsaved,
            progress::KEY => &mut self.progress_unsaved,
            _ => return,
        };
        // Drawn again only when there is something new to say about it, not
        // after every move that was saved as it should be.
        if std::mem::replace(unsaved, failed) != failed {
            self.show(context);
        }
    }

    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        let news = self.library.shelf(context, name, &result);
        self.library_news(context, news);
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run("go", App::new()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kobo-go: {error}");
            ExitCode::FAILURE
        }
    }
}
