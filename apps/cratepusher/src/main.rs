//! Crate Pusher: push every crate onto a mark.
//!
//! The floor is a picture this app draws, with a tap area over each square.
//! A tap says where the keeper or a crate should end up and the panel goes
//! straight there. Walked step by step, crossing a room would cost a dozen
//! updates to say what one says.
mod art;
mod canvas;
mod fit;
mod game;
mod lettering;
mod levels;
mod recover;
mod saved;
mod sheet;
mod small;
mod sprites;
#[cfg(test)]
mod tests;
mod yard;

use art::{FloorArt, Plan, SheetArt};
use game::Game;
use kobo_sdk::game::{self as chrome, Menu, Tap};
use kobo_sdk::{
    action_id, ActionId, BannerLevel, Context, DisplayMetrics, KoboApp, PictureHandle, Screen,
    ScreenBuilder, StoreResult, TilePicture,
};
use kobo_state::draft::{Draft, Status};
use levels::{Grade, Level, Way};
use sheet::{Entry, Progress, SheetPlan};
use std::cell::Cell;
use std::process::ExitCode;
use yard::Yard;

const TITLE: &str = "Crate Pusher";
const FLOOR: PictureHandle = PictureHandle(1);
const SHEET: PictureHandle = PictureHandle(2);
/// Taller than any panel, so that the picture is held to the room there is.
const ANY_HEIGHT_MM: u16 = 1_000;
/// Squares stop growing here, which only the very smallest levels reach.
const LARGEST_SQUARE_TENTH_MM: i32 = 170;

const GOAL: &str = "Push every crate onto a ring.";
const CHOSEN: &str = "Tap a dot to push the crate there, or the crate to let go.";
const NO_PUSH: &str = "That crate cannot be pushed from where you stand.";
const NO_WALK: &str = "There is no way through to that square.";
const STUCK: &str = "The crossed crate can no longer reach a ring. Undo takes it back.";
const ALL_STUCK: &str = "The crossed crates can no longer reach a ring. Undo goes back.";
const TOO_LONG: &str = "This is as many steps as one level can keep. Restart to go on.";
const SOLUTION_START: &str = "This is the start. Each step pushes one crate in one straight line.";
const RESTARTED: &str = "Every crate is back. Undo returns to where you were.";
const NOT_SAVED: &str = "The last moves are not saved.";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum View {
    #[default]
    Play,
    List,
    Rules,
    /// The stored solution, after this many of its legs.
    Solution(usize),
}

/// The room for the floor, and what it was worked out for.
type FloorRoom = (DisplayMetrics, [bool; 3], (i32, i32));

struct CratePusher {
    levels: Vec<Level>,
    game: Game,
    view: View,
    menu: Menu,
    /// The square of the crate in hand.
    chosen: Option<usize>,
    /// Where it can be pushed, and the steps that take it there.
    routes: Vec<(usize, String)>,
    notice: Option<&'static str>,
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
    floor_held: Option<FloorArt>,
    sheet_held: Option<SheetArt>,
    room: Cell<Option<FloorRoom>>,
}

impl Default for CratePusher {
    fn default() -> Self {
        let levels = levels::pack();
        Self {
            game: Game::new(0, &levels),
            levels,
            view: View::Play,
            menu: Menu::default(),
            chosen: None,
            routes: Vec::new(),
            notice: None,
            grade: Grade::Easy,
            page: 0,
            rules_page: 0,
            draft: Draft::restored(Vec::new(), saved::LIMIT).expect("bounded empty draft"),
            active: None,
            loaded: false,
            load_error: None,
            set_aside: recover::SetAside::default(),
            floor_held: None,
            sheet_held: None,
            room: Cell::new(None),
        }
    }
}

fn counted(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

fn level_name(index: usize) -> String {
    format!("level-{index}")
}

fn grade_name(grade: Grade) -> String {
    format!("grade-{}", grade.key())
}

fn picture((width, height): (i32, i32), handle: PictureHandle) -> TilePicture {
    TilePicture::new(
        handle,
        u32::try_from(width).unwrap_or(0),
        u32::try_from(height).unwrap_or(0),
    )
}

impl CratePusher {
    fn save(&mut self, context: &mut Context) {
        let bytes =
            saved::encode(&self.game, &self.levels).expect("a bounded game fits its record");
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

    fn level(&self) -> &Level {
        &self.levels[self.game.level]
    }

    fn is_done(&self) -> bool {
        self.game.is_done(&self.levels)
    }

    /// The line under the floor. It is empty while there is nothing to say,
    /// because a line that never changes is one nobody reads when it does.
    fn line(&self) -> String {
        if let Some(notice) = self.notice {
            return notice.to_owned();
        }
        if self.is_done() {
            return done_line(
                self.game.play.pushes(),
                self.game.play.shown,
                self.level().fewest,
            );
        }
        if self.chosen.is_some() {
            return CHOSEN.to_owned();
        }
        match self.game.yard.stuck(self.level()).len() {
            0 if self.game.play.turns.is_empty() => first_line(self.level()),
            0 => String::new(),
            1 => STUCK.to_owned(),
            _ => ALL_STUCK.to_owned(),
        }
    }

    fn play_screen(&self, picture: TilePicture, plan: Option<Plan>, line: &str) -> Screen {
        let done = self.is_done();
        let mut screen = ScreenBuilder::new("cratepusher").game_top_bar(
            TITLE,
            self.menu,
            [("solution", "Show solution")],
        );
        if self.save_failed() {
            screen = screen
                .banner(BannerLevel::Error, NOT_SAVED)
                .banner_action("retry-save", "Retry saving");
        }
        let pushes = self.game.play.pushes();
        screen = if done {
            // The last crate turns the page into the end of the level: what
            // was done over the floor it was done on.
            let grade = self.level().grade;
            let (solved, all) = self.solved_in(grade);
            screen
                .heading(format!("Solved in {}", counted(pushes, "push", "pushes")))
                .section_with_value(
                    self.level().name(),
                    format!("{solved} of {all} {} solved", grade.name()),
                )
        } else {
            screen.section_with_value(
                self.level().name(),
                format!("Pushes {pushes} · Fewest {}", self.level().fewest),
            )
        };
        screen = screen.unframed_picture(picture, ANY_HEIGHT_MM);
        if let Some(plan) = plan {
            screen = screen.picture_links(plan.links(self.level()));
        }
        if !line.is_empty() {
            screen = screen.secondary(line);
        }
        let actions = if done {
            [("levels", "Levels"), ("next", "Next level")]
        } else {
            [("restart", "Restart"), ("levels", "Levels")]
        };
        screen.game_actions(true, actions).build()
    }

    /// The room the floor has on this panel. It is measured once and kept,
    /// because every tap asks and the answer changes only with the panel, the
    /// text size and a banner over the floor.
    fn floor_room(&self, context: &Context) -> (i32, i32) {
        let metrics = context.metrics();
        let solution = matches!(self.view, View::Solution(_));
        let shape = [self.save_failed(), solution, self.is_done()];
        if let Some((known, measured, room)) = self.room.get() {
            if known == metrics && measured == shape {
                return room;
            }
        }
        // The longest thing the line can say, so no message moves the floor.
        let longest = [CHOSEN, STUCK, TOO_LONG, SOLUTION_START]
            .map(str::to_owned)
            .into_iter()
            .chain(self.levels.iter().map(first_line))
            .max_by_key(|line| line.chars().count())
            .unwrap_or_default();
        let room = fit::room(&metrics, |picture, line| {
            let line = if line { longest.as_str() } else { "" };
            if solution {
                self.solution_screen(picture, 1, line)
            } else {
                self.play_screen(picture, None, line)
            }
        });
        self.room.set(Some((metrics, shape, room)));
        room
    }

    fn floor_plan(&self, context: &Context) -> Plan {
        Plan::within(
            self.floor_room(context),
            self.level(),
            context.metrics().tenth_mm(LARGEST_SQUARE_TENTH_MM),
        )
    }

    fn floor_art(&self, context: &Context) -> FloorArt {
        FloorArt {
            plan: self.floor_plan(context),
            level: self.game.level,
            yard: self.game.yard.clone(),
            facing: faced(self.game.play.turns.last()).0,
            pushing: faced(self.game.play.turns.last()).1,
            chosen: self.chosen,
            dots: self.routes.iter().map(|(cell, _)| *cell).collect(),
        }
    }

    /// The floor as the solution leaves it after `leg` legs, with the crate
    /// that last moved framed.
    fn solution_art(&self, context: &Context, leg: usize) -> FloorArt {
        let level = self.level();
        let mut yard = Yard::new(level);
        let mut moved = None;
        let mut facing = Way::Down;
        for steps in yard::legs(level.solution).into_iter().take(leg) {
            yard.follow(level, steps);
            moved = steps.chars().last().and_then(Way::read).and_then(|way| {
                facing = way;
                level.step(yard.keeper, way)
            });
        }
        FloorArt {
            plan: self.floor_plan(context),
            level: self.game.level,
            yard,
            facing,
            pushing: moved.is_some(),
            chosen: moved,
            dots: Vec::new(),
        }
    }

    fn solution_line(&self, leg: usize) -> String {
        if leg == 0 {
            return SOLUTION_START.to_owned();
        }
        let legs = yard::legs(self.level().solution).len();
        format!("Step {leg} of {legs}. The framed crate has moved.")
    }

    fn solution_screen(&self, picture: TilePicture, leg: usize, line: &str) -> Screen {
        let level = self.level();
        let pushed: usize = yard::legs(level.solution)
            .into_iter()
            .take(leg)
            .map(yard::pushes_in)
            .sum();
        let screen = ScreenBuilder::new("cratepusher-solution")
            .top_bar("Solution")
            .owns_back(true)
            .section_with_value(level.name(), format!("Pushes {pushed} of {}", level.fewest))
            .unframed_picture(picture, ANY_HEIGHT_MM);
        let screen = if line.is_empty() {
            screen
        } else {
            screen.secondary(line)
        };
        screen
            .page_turns("page-previous", "page-next")
            .action_bar([("page-previous", "Previous"), ("page-next", "Next")])
            .build()
    }

    /// The levels of the grade being looked at, by their place in the pack.
    fn graded(&self) -> Vec<usize> {
        (0..self.levels.len())
            .filter(|&index| self.levels[index].grade == self.grade)
            .collect()
    }

    /// How many levels of a grade are solved, and how many it has.
    fn solved_in(&self, grade: Grade) -> (usize, usize) {
        let graded = || (0..self.levels.len()).filter(|&at| self.levels[at].grade == grade);
        (
            graded().filter(|&at| self.is_solved(at)).count(),
            graded().count(),
        )
    }

    fn is_solved(&self, index: usize) -> bool {
        self.game.solved.contains_key(self.levels[index].key)
    }

    fn sheet_plan(&self, context: &Context) -> SheetPlan {
        let metrics = context.metrics();
        let room = fit::room(&metrics, |picture, _| {
            self.list_screen(picture, Vec::new(), (0, 2))
        });
        SheetPlan::within(room, &metrics, 150, 2)
    }

    /// The levels on the page of the list being looked at, and which page of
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

    /// One level in the list, drawn as it was left.
    fn entry(&self, index: usize) -> (usize, Yard, Entry) {
        let level = &self.levels[index];
        let (yard, begun) = self.game.standing(index, &self.levels);
        let best = self.game.solved.get(level.key);
        let (progress, fact) = match best {
            _ if begun => (Progress::Started, "Started".to_owned()),
            Some(Some(pushes)) => (Progress::Solved, format!("Solved in {pushes}")),
            Some(None) => (Progress::Solved, "Solved".to_owned()),
            None => (Progress::Untouched, counted(level.fewest, "push", "pushes")),
        };
        let entry = Entry {
            title: level.number.to_string(),
            facts: vec![fact, level.collection_name()],
            progress,
            current: index == self.game.level,
        };
        (index, yard, entry)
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
        let screen = ScreenBuilder::new("cratepusher-list")
            .top_bar("Levels")
            .owns_back(true)
            .segmented(
                chosen,
                Grade::ALL.map(|grade| (grade_name(grade), grade.name())),
            )
            .section_with_value("Fewest pushes first", format!("{solved} of {all} solved"))
            .unframed_picture(picture, ANY_HEIGHT_MM)
            .picture_links(links);
        paged(screen, page, pages).build()
    }

    fn rules_pages(&self, context: &Context) -> Vec<Vec<String>> {
        context.paginate(
            &format!(
                "Push every crate onto a ring. You can push one crate at a time and never pull. A crate on a ring turns black.

Tap a square to walk there. Tap a crate and dots mark every square it can be pushed to while the others stay where they are. Tap a dot, and you walk round and push it there in the fewest pushes.

Only pushes are counted, so walk as much as you like. Fewest is the smallest number of pushes that solves the level.

Undo has no limit and is kept when the app is closed. It takes back one tapped push at a time. Walking about between two pushes counts as one step. Undo also takes back a restart, until you leave the level.

A crate that can never reach a ring from where it stands is crossed out. Other ways of getting stuck are yours to spot.

Show solution, in the menu at the top, goes through a shortest solution one step at a time without touching your own game. While your crates still stand as they do in that solution, it opens at the same place. A level solved after that is ticked but does not count as your best, unless you restart it first.

Your place is kept in the last {} levels you left unfinished.

The {} levels are by David W. Skinner, from his Microban sets. They run from the fewest pushes to the most.",
                game::PARKED,
                self.levels.len()
            ),
            true,
        )
    }

    fn rules_screen(&self, context: &Context) -> Screen {
        let pages = self.rules_pages(context);
        let page = self.rules_page.min(pages.len().saturating_sub(1));
        let screen = ScreenBuilder::new("cratepusher-rules")
            .top_bar(chrome::RULES_LABEL)
            .owns_back(true);
        let screen = pages[page].iter().fold(screen, ScreenBuilder::text);
        paged(screen, page, pages.len()).build()
    }

    fn screen(&self, context: &Context) -> Screen {
        if !self.loaded {
            let head = || ScreenBuilder::new("cratepusher").top_bar(TITLE);
            return match &self.load_error {
                Some(error) => self.set_aside.screen(
                    head,
                    &context.metrics(),
                    error,
                    &recover::Wording {
                        title: "Cannot open your levels",
                        kept: "What was saved has been kept.",
                        explain: "What was saved stays on the Kobo as a separate copy, and Crate Pusher starts again with nothing solved.",
                    },
                ),
                None => head().text("Opening your level…").build(),
            };
        }
        match self.view {
            View::Play => {
                let plan = self.floor_plan(context);
                self.play_screen(picture(plan.size(), FLOOR), Some(plan), &self.line())
            }
            View::Solution(leg) => {
                let size = self.floor_plan(context).size();
                self.solution_screen(picture(size, FLOOR), leg, &self.solution_line(leg))
            }
            View::List => {
                let plan = self.sheet_plan(context);
                let (listed, at) = self.listed(plan);
                self.list_screen(
                    picture(plan.size(), SHEET),
                    plan.links(listed.len(), |place| level_name(listed[place])),
                    at,
                )
            }
            View::Rules => self.rules_screen(context),
        }
    }

    /// Hands over the picture if it has changed, then the screen it is on.
    fn show(&mut self, context: &mut Context) {
        let floor = match self.view {
            View::Play if self.loaded => Some(self.floor_art(context)),
            View::Solution(leg) if self.loaded => Some(self.solution_art(context, leg)),
            _ => None,
        };
        if let Some(art) = floor {
            if self.floor_held.as_ref() != Some(&art) {
                let (width, height, pixels) = art.draw(&self.levels).into_picture();
                context.put_picture(FLOOR, width, height, pixels);
                self.floor_held = Some(art);
            }
        }
        if self.loaded && self.view == View::List {
            let art = self.sheet_art(context);
            if self.sheet_held.as_ref() != Some(&art) {
                let (width, height, pixels) = art.draw(&self.levels).into_picture();
                context.put_picture(SHEET, width, height, pixels);
                self.sheet_held = Some(art);
            }
        }
        context.set_screen(self.screen(context));
    }

    /// Opens the list at the page holding the level being played.
    fn open_list(&mut self, context: &Context) {
        self.grade = self.level().grade;
        let length = self.sheet_plan(context).page_length();
        self.page = (self.level().number - 1) / length;
        self.view = View::List;
    }

    fn open_level(&mut self, level: usize) {
        self.game.open(level, &self.levels);
        self.view = View::Play;
    }

    fn open_solution(&mut self) {
        if !self.is_done() {
            self.game.play.shown = true;
        }
        // The first look goes to the move that comes next, if the crates still
        // stand where this solution takes them.
        let level = self.level();
        let mut yard = Yard::new(level);
        let mut leg = 0;
        for (index, steps) in yard::legs(level.solution).into_iter().enumerate() {
            yard.follow(level, steps);
            if yard.crates == self.game.yard.crates && !self.is_done() {
                leg = index + 1;
            }
        }
        self.view = View::Solution(leg);
    }

    /// A tap on a square of floor: the crate in hand is pushed there, or a
    /// crate is picked up, or the keeper walks there.
    fn square(&mut self, cell: usize, held: Option<usize>, routes: &[(usize, String)]) {
        if self.is_done() {
            return;
        }
        if self.game.is_full() {
            self.notice = Some(TOO_LONG);
        } else if let Some((_, steps)) = routes.iter().find(|(to, _)| *to == cell) {
            self.game.take(steps.clone(), &self.levels);
        } else if self.game.yard.crates[cell] {
            if held == Some(cell) {
                return;
            }
            let routes = self.game.yard.pushes(self.level(), cell);
            if routes.is_empty() {
                self.notice = Some(NO_PUSH);
            } else {
                self.routes = routes;
                self.chosen = Some(cell);
            }
        } else if cell != self.game.yard.keeper && !self.game.walk(cell, &self.levels) {
            self.notice = Some(NO_WALK);
        }
    }

    fn play_action(&mut self, context: &mut Context, action: ActionId) {
        // Whatever was in hand is put down by the next tap, whatever it is.
        let held = self.chosen.take();
        let routes = std::mem::take(&mut self.routes);
        let is = |name: &str| action == action_id(name);
        match self.menu.read(action) {
            Some(Tap::Menu) => (self.chosen, self.routes) = (held, routes),
            Some(Tap::Undo) => {
                if !self.game.undo(&self.levels) {
                    self.notice = Some(chrome::NOTHING_TO_UNDO);
                }
            }
            Some(Tap::Rules) => {
                self.rules_page = 0;
                self.view = View::Rules;
            }
            Some(Tap::NewGame) => self.open_list(context),
            None if is("next") => self.open_level(self.game.next(&self.levels)),
            None if is("levels") => self.open_list(context),
            None if is("restart") => {
                if self.game.play.turns.is_empty() {
                    self.notice = Some("Nothing has moved yet.");
                } else {
                    self.game.restart(&self.levels);
                    self.notice = Some(RESTARTED);
                }
            }
            None if is("solution") => self.open_solution(),
            None if is("retry-save") => {
                self.draft.retry();
                self.pump(context);
            }
            None => {
                let floor = &self.level().floor;
                let cell = (0..floor.len()).find(|&cell| floor[cell] && is(&art::cell_name(cell)));
                if let Some(cell) = cell {
                    self.square(cell, held, &routes);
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
        } else if let Some(index) = (0..self.levels.len()).find(|&i| is(&level_name(i))) {
            self.open_level(index);
        }
    }

    /// Turns the page of whichever screen has pages. Returns false for a
    /// screen that has none, or at either end.
    fn turn(&mut self, context: &Context, forward: bool) -> bool {
        let (page, pages) = match self.view {
            View::List => self.listed(self.sheet_plan(context)).1,
            View::Rules => (self.rules_page, self.rules_pages(context).len()),
            View::Solution(leg) => (leg, yard::legs(self.level().solution).len() + 1),
            View::Play => return false,
        };
        let turned = if forward {
            (page + 1).min(pages.saturating_sub(1))
        } else {
            page.saturating_sub(1)
        };
        match self.view {
            View::List => self.page = turned,
            View::Solution(_) => self.view = View::Solution(turned),
            _ => self.rules_page = turned,
        }
        turned != page
    }
}

/// What is said before the first move: which of the author's levels it is.
fn first_line(level: &Level) -> String {
    format!("{}. {GOAL}", level.source())
}

/// What is said under a finished floor, whose heading already has the pushes.
fn done_line(pushes: usize, shown: bool, fewest: usize) -> String {
    if shown {
        "The solution was looked at first, so this does not count as a best.".to_owned()
    } else if pushes <= fewest {
        "That is the fewest there is.".to_owned()
    } else {
        format!("The fewest is {fewest}.")
    }
}

/// Which way the keeper faces after a turn, and whether he was pushing. At
/// the start of a level he looks out of the page.
fn faced(turn: Option<&String>) -> (Way, bool) {
    let last = turn.and_then(|turn| turn.chars().last());
    last.and_then(|letter| Some((Way::read(letter)?, letter.is_ascii_uppercase())))
        .unwrap_or((Way::Down, false))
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

impl KoboApp for CratePusher {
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
            } => match saved::decode(&bytes, &self.levels) {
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
        self.floor_held = None;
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
            View::List | View::Rules | View::Solution(_)
                if is("page-next") || is("page-previous") =>
            {
                self.turn(context, is("page-next"));
            }
            View::List => self.list_action(action),
            View::Rules | View::Solution(_) => {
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
    match kobo_sdk::run("cratepusher", CratePusher::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kobo-cratepusher: {error}");
            ExitCode::FAILURE
        }
    }
}
