//! Word searches on real subjects, with a sentence in the letters left over.
//!
//! The whole puzzle is one page: the grid, and every word under it. A word is
//! chosen by tapping its two ends, because dragging a finger over a slow
//! panel draws nothing until it is lifted.

mod art;
mod game;
mod ink;
mod puzzles;
mod recover;
mod saved;
mod sheet;

use art::{Contents, Line, Page, Plan};
use game::{Progress, Tapped};
use kobo_sdk::game::{self as chrome, Menu, Tap};
use kobo_sdk::{
    action_id, ActionId, BannerLevel, Context, DialogAction, DisplayMetrics, Glyph, KoboApp,
    Orientation, Position, RowLead, Screen, ScreenBuilder, StoreResult,
};
use kobo_state::draft::{Draft, Status};
use puzzles::{Puzzle, SQUARES};
use sheet::{link, room_on, Link, Sheet};
use std::process::ExitCode;

const NAME: &str = "wordsearch";
const TITLE: &str = "Word Search";
/// Where the handles of the pictures are counted from: the grid, and whatever
/// is under it or stands on a page of its own.
const GRID: u32 = 100;
const PAGE: u32 = 200;

/// What the menu holds after New game.
const MENU: [(&str, &str); 4] = [
    ("show", "Show a first letter"),
    ("words", "Word list"),
    ("restart", "Restart puzzle"),
    ("puzzles", "Puzzles"),
];

const RULES: &str = "Find every word on the list. A word runs in a straight line, forwards or backwards, across, down or slanting. Spaces and marks are left out, so Loch Ness is LOCHNESS.\n\nTap the first letter of a word and then its last, or the last and then the first. The word is ringed and struck off the list. Tap the marked letter again to take the mark away.\n\nWords may cross and share letters.\n\nWhen every word is found, the letters that no word used spell a sentence about the subject. Read them row by row from the top.\n\nMore has these:\nShow a first letter marks where one missing word starts.\nWord list sets the words in ordinary type, at the text size of the reader. Tapping the words under the grid opens it too.\nRestart puzzle takes every ring away.\nPuzzles is the list of puzzles.\nNew game opens the next puzzle not yet started.\n\nWhat you find is saved as you go.";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum View {
    #[default]
    Shelf,
    Board,
    Words,
    Restart,
    Rules,
}

struct WordSearch {
    puzzles: &'static [Puzzle],
    games: Vec<Progress>,
    current: usize,
    view: View,
    /// The first letter chosen, or the one that was asked for.
    mark: Option<usize>,
    /// The answer to the last tap, in place of the count.
    notice: Option<String>,
    loaded: bool,
    load_error: Option<String>,
    set_aside: recover::SetAside,
    draft: Draft,
    active: Option<u64>,
    menu: Menu,
    shelf_page: usize,
    words_page: usize,
    rules_page: usize,
    rules_from_shelf: bool,
}

impl Default for WordSearch {
    fn default() -> Self {
        let puzzles = puzzles::all();
        Self {
            puzzles,
            games: puzzles.iter().map(Progress::new).collect(),
            current: 0,
            view: View::Shelf,
            mark: None,
            notice: None,
            loaded: false,
            load_error: None,
            set_aside: recover::SetAside::default(),
            draft: Draft::restored(Vec::new(), saved::LIMIT).expect("empty draft"),
            active: None,
            menu: Menu::default(),
            shelf_page: 0,
            words_page: 0,
            rules_page: 0,
            rules_from_shelf: false,
        }
    }
}

/// Turns a taken page number and a count of pages into the turns at the foot,
/// which a list of one page goes without.
fn turns(screen: ScreenBuilder, name: &str, page: usize, pages: usize) -> ScreenBuilder {
    if pages < 2 {
        return screen;
    }
    screen
        .page_turns(format!("{name}-previous"), format!("{name}-next"))
        .page_position(
            u16::try_from(page + 1).unwrap_or(1),
            u16::try_from(pages).unwrap_or(1),
        )
}

impl WordSearch {
    fn puzzle(&self) -> &'static Puzzle {
        &self.puzzles[self.current]
    }

    fn game(&self) -> &Progress {
        &self.games[self.current]
    }

    fn save(&mut self, context: &mut Context) {
        let playing = self.view != View::Shelf;
        self.draft
            .replace(saved::encode(
                self.puzzles,
                &self.games,
                self.current,
                playing,
            ))
            .expect("bounded record");
        self.pump(context);
    }

    fn pump(&mut self, context: &mut Context) {
        if let Some(write) = self.draft.begin() {
            self.active = Some(write.revision);
            context.store().save(saved::KEY, write.bytes);
        }
    }

    fn show(&self, context: &mut Context) {
        let screen = self.screen(context);
        context.set_screen(screen);
    }

    /// The page as it stands. The puzzle's picture goes out through `context`
    /// on the way.
    fn screen(&self, context: &mut Context) -> Screen {
        match self.view {
            _ if !self.loaded => self.opening_screen(context),
            View::Shelf => self.shelf_screen(context),
            View::Board => self.board_screen(context),
            View::Words => self.words_screen(context),
            View::Restart => self.restart_screen(),
            View::Rules => self.rules_screen(context),
        }
    }

    fn opening_screen(&self, context: &Context) -> Screen {
        let head = || ScreenBuilder::new(NAME).top_bar(TITLE);
        match &self.load_error {
            Some(error) => self.set_aside.screen(
                head,
                &context.metrics(),
                error,
                &recover::Wording {
                    title: "Cannot open progress",
                    kept: "Your saved puzzles have been kept.",
                    explain: "What was saved stays on the reader as a separate copy, and every puzzle starts again with nothing found.",
                },
            ),
            None => head().text("Opening puzzles…").build(),
        }
    }

    /// Says that the last change is not on the disk, above whatever is shown.
    /// The puzzle stays open under it, since nothing found is lost while the
    /// app is.
    fn warned(&self, screen: ScreenBuilder) -> ScreenBuilder {
        if matches!(self.draft.status(), Status::Failed(_)) {
            screen
                .banner(
                    BannerLevel::Attention,
                    "Not saved. The reader may be full. Remove something, then retry.",
                )
                .banner_action("retry-save", "Retry saving")
        } else {
            screen
        }
    }

    // The list of puzzles.

    fn shelf_head(&self) -> ScreenBuilder {
        let finished = self.games.iter().filter(|game| game.solved_once).count();
        self.warned(
            ScreenBuilder::new(NAME)
                .top_bar(TITLE)
                .top_bar_action(chrome::RULES, chrome::RULES_LABEL),
        )
        .secondary(format!("{finished} of {} finished", self.puzzles.len()))
    }

    /// The contents round their picture.
    fn shelf(&self, sheet: Sheet, page: usize, pages: usize) -> Screen {
        turns(sheet.on(self.shelf_head()), "shelf", page, pages).build()
    }

    fn contents(&self, metrics: &DisplayMetrics) -> Contents {
        let room = room_on(metrics, |sheet| self.shelf(sheet, 0, 99));
        Contents::new(metrics, metrics.content_width(), room, self.puzzles)
    }

    fn shelf_screen(&self, context: &mut Context) -> Screen {
        let contents = self.contents(&context.metrics());
        let page = self.shelf_page.min(contents.pages() - 1);
        let canvas = contents.draw(self.puzzles, &self.games, page);
        let links: Vec<Link> = contents
            .lines(page)
            .into_iter()
            .filter_map(|(line, place)| match line {
                Line::Puzzle(index) => Some(link(&format!("puzzle-{index}"), place)),
                Line::Section(_) => None,
            })
            .collect();
        match Sheet::new(context, PAGE, &canvas, &links) {
            Some(sheet) => self.shelf(sheet, page, contents.pages()),
            None => undrawn(self.shelf_head()),
        }
    }

    /// Opens the list at the page holding the puzzle just played.
    fn open_shelf(&mut self, context: &Context) {
        self.view = View::Shelf;
        self.shelf_page = self.contents(&context.metrics()).page_of(self.current);
    }

    // The puzzle.

    /// One line over the grid: the answer to the last tap, or the count.
    fn line(&self) -> String {
        if let Some(notice) = &self.notice {
            return notice.clone();
        }
        let count = self.puzzle().words.len();
        if self.game().solved() {
            let shown = match self.game().shown {
                0 => String::new(),
                1 => ", 1 first letter shown".into(),
                more => format!(", {more} first letters shown"),
            };
            return format!("All {count} words found{shown}");
        }
        format!("{} of {count} words found", self.game().count())
    }

    fn board_head(&self, line: &str) -> ScreenBuilder {
        let screen = ScreenBuilder::new(NAME).owns_back(true).game_top_bar(
            &self.puzzle().title,
            self.menu,
            MENU,
        );
        self.warned(screen).secondary(line)
    }

    fn board_screen(&self, context: &mut Context) -> Screen {
        if self.game().solved() {
            return self.finished_screen(context);
        }
        let puzzle = self.puzzle();
        let metrics = context.metrics();
        // Measured with the longest line this puzzle can put over the grid,
        // so that an answer never changes the size of a square.
        let longest = puzzle
            .words
            .iter()
            .map(|word| marked_line(&word.text))
            .max_by_key(String::len)
            .unwrap_or_default();
        let room = room_on(&metrics, |sheet| {
            sheet.on(self.board_head(&longest)).build()
        });
        let plan = Plan::new(&metrics, metrics.content_width(), room, puzzle);
        let page = Page {
            puzzle,
            found: &self.game().found,
            mark: self.mark,
            finished: false,
        };
        let head = self.board_head(&self.line());
        let grid = Sheet::whole(context, GRID, art::grid(&plan, &page), &square_links(&plan));
        let whole = ink::Place::new(0, 0, plan.width, plan.list_height);
        let list = art::list(&metrics, &plan, &page);
        let list = Sheet::new(context, PAGE, &list, &[link("words", whole)]);
        match (grid, list) {
            (Some(grid), Some(list)) => list.on(grid.on(head)).build(),
            _ => undrawn(head),
        }
    }

    /// The finished grid, and under it the sentence it leaves.
    fn finished_screen(&self, context: &mut Context) -> Screen {
        let puzzle = self.puzzle();
        let metrics = context.metrics();
        let next = self.next_puzzle();
        let dress = |grid: Sheet, sentence: Sheet| {
            let screen = sentence.on(grid.on(self.board_head(&self.line())));
            if next.is_some() {
                screen.bottom_action("next", "Next puzzle").build()
            } else {
                screen.bottom_action("puzzles", "Puzzles").build()
            }
        };
        let width = metrics.content_width();
        let room = room_on(&metrics, |sheet| dress(sheet, Sheet::default()));
        let gap = sheet::space(&metrics);
        let plan = Plan::grid_only((room - gap - art::sentence_room(&metrics)).min(width));
        let side = plan.square * i32::try_from(puzzles::SIDE).unwrap_or(1);
        let page = Page {
            puzzle,
            found: &self.game().found,
            mark: None,
            finished: true,
        };
        let grid = Sheet::whole(context, GRID, art::grid(&plan, &page), &[]);
        let sentence = art::sentence(&metrics, (width, room - side - gap), puzzle);
        let sentence = Sheet::new(context, PAGE, &sentence, &[]);
        match (grid, sentence) {
            (Some(grid), Some(sentence)) => dress(grid, sentence),
            _ => undrawn(self.board_head(&self.line())),
        }
    }

    /// The next puzzle down the list with nothing found in it, then the next
    /// one not finished, going round to the top.
    fn next_puzzle(&self) -> Option<usize> {
        let count = self.puzzles.len();
        let after = || (1..count).map(|step| (self.current + step) % count);
        after()
            .find(|index| !self.games[*index].started() && !self.games[*index].solved_once)
            .or_else(|| after().find(|index| !self.games[*index].solved_once))
    }

    fn open(&mut self, index: usize) {
        self.current = index.min(self.puzzles.len().saturating_sub(1));
        self.mark = None;
        self.notice = None;
        self.view = View::Board;
    }

    // The words in ordinary type.

    fn words_head() -> ScreenBuilder {
        ScreenBuilder::new(NAME)
            .owns_back(true)
            .top_bar("Word list")
    }

    fn word_rows(&self) -> Vec<(&'static str, &'static str, bool)> {
        self.puzzle()
            .words
            .iter()
            .zip(&self.game().found)
            .map(|(word, found)| {
                // Said on both, so that every row is the same height.
                let detail = if *found { "Found" } else { "Not found yet" };
                (word.text.as_str(), detail, *found)
            })
            .collect()
    }

    fn word_pages(&self, context: &Context) -> Vec<Vec<usize>> {
        let rows: Vec<(&str, &str)> = self
            .word_rows()
            .iter()
            .map(|(word, detail, _)| (*word, *detail))
            .collect();
        context.paginate_rows_under(
            &rows,
            true,
            Position::AtTheFoot,
            &Self::words_head().build(),
        )
    }

    fn words_screen(&self, context: &Context) -> Screen {
        let rows = self.word_rows();
        let pages = self.word_pages(context);
        let page = self.words_page.min(pages.len().saturating_sub(1));
        // One list, so that a tick and a number share a column and the words
        // under each other start on the same line. Tapping a word asks for
        // nothing: it only leads back to the grid, where it has to be looked
        // for.
        let shown = pages.get(page).into_iter().flatten().map(|index| {
            let (word, detail, found) = rows[*index];
            let lead = if found {
                RowLead::from(Glyph::Check)
            } else {
                RowLead::Number(u16::try_from(index + 1).unwrap_or(u16::MAX))
            };
            (format!("word-{index}"), word, detail, lead)
        });
        let screen = Self::words_head().rows(shown);
        turns(screen, "words", page, pages.len()).build()
    }

    fn restart_screen(&self) -> Screen {
        ScreenBuilder::new(NAME)
            .top_bar(&self.puzzle().title)
            .owns_back(true)
            .confirmation(
                "Restart puzzle?",
                "Every ring is taken away. The puzzle stays marked on the list if you have finished it before.",
                DialogAction::new("confirm-restart", "Restart"),
                DialogAction::new("board", "Keep playing"),
            )
            .build()
    }

    fn rules_screen(&self, context: &Context) -> Screen {
        let pages = context.paginate(RULES, true);
        let page = self.rules_page.min(pages.len().saturating_sub(1));
        let mut screen = ScreenBuilder::new(NAME)
            .top_bar(chrome::RULES_LABEL)
            .owns_back(true);
        for paragraph in pages.get(page).into_iter().flatten() {
            screen = screen.text(paragraph);
        }
        turns(screen, "rules", page, pages.len()).build()
    }

    // Taps.

    fn shared_tap(&mut self, tap: Tap) {
        match tap {
            // There is no Undo at the foot: a ring is only ever drawn round a
            // word that is there.
            Tap::Menu | Tap::Undo => {}
            Tap::Rules => {
                self.rules_page = 0;
                self.rules_from_shelf = self.view == View::Shelf;
                self.view = View::Rules;
            }
            Tap::NewGame => match self.next_puzzle() {
                Some(next) => self.open(next),
                None => {
                    self.notice = Some("Every other puzzle is finished.".into());
                }
            },
        }
    }

    fn board_tap(&mut self, context: &Context, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        let puzzle = self.puzzle();
        if is("show") {
            if let Some((index, cell)) = self.games[self.current].show_first_letter(puzzle) {
                self.mark = Some(cell);
                self.notice = Some(marked_line(&puzzle.words[index].text));
            }
        } else if is("words") {
            self.words_page = 0;
            self.view = View::Words;
        } else if is("restart") {
            if self.game().started() {
                self.view = View::Restart;
            } else {
                self.notice = Some("Nothing has been found yet.".into());
            }
        } else if is("puzzles") {
            self.open_shelf(context);
        } else if is("next") {
            if let Some(next) = self.next_puzzle() {
                self.open(next);
            }
        } else if self.game().solved() {
            // A finished grid is for reading.
        } else if let Some(cell) = (0..SQUARES).find(|cell| is(&format!("cell-{cell}"))) {
            let answer = self.games[self.current].tap(puzzle, &mut self.mark, cell);
            self.notice = match answer {
                Tapped::Marked | Tapped::Unmarked => None,
                Tapped::Found(index) => Some(format!(
                    "{}, {} of {}",
                    puzzle.words[index].text,
                    self.game().count(),
                    puzzle.words.len()
                )),
                Tapped::Already(index) => {
                    Some(format!("{} is already ringed.", puzzle.words[index].text))
                }
                Tapped::Nothing => Some("No listed word there.".into()),
            };
            if self.game().solved() {
                self.notice = None;
            }
        }
    }

    fn turn(page: &mut usize, pages: usize, name: &str, action: ActionId) {
        if action == action_id(&format!("{name}-previous")) {
            *page = page.saturating_sub(1);
        } else if action == action_id(&format!("{name}-next")) {
            *page = (*page + 1).min(pages.saturating_sub(1));
        }
    }

    fn back(&mut self, context: &Context) {
        match self.view {
            View::Shelf => {}
            View::Board => self.open_shelf(context),
            View::Rules if self.rules_from_shelf => self.view = View::Shelf,
            View::Rules | View::Words | View::Restart => self.view = View::Board,
        }
    }

    /// Reads one tap on a screen that is open and saved or saving.
    fn tapped(&mut self, context: &Context, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        if matches!(self.view, View::Board | View::Shelf) {
            // The answer to one tap goes with the next.
            self.notice = None;
            if let Some(tap) = self.menu.read(action) {
                self.shared_tap(tap);
                return;
            }
        }
        if action == ActionId::BACK || is("board") {
            self.back(context);
            return;
        }
        match self.view {
            View::Shelf => {
                if let Some(index) =
                    (0..self.puzzles.len()).find(|index| is(&format!("puzzle-{index}")))
                {
                    self.open(index);
                } else {
                    let pages = self.contents(&context.metrics()).pages();
                    Self::turn(&mut self.shelf_page, pages, "shelf", action);
                }
            }
            View::Board => self.board_tap(context, action),
            View::Words => {
                if (0..self.puzzle().words.len()).any(|index| is(&format!("word-{index}"))) {
                    self.view = View::Board;
                } else {
                    let pages = self.word_pages(context).len();
                    Self::turn(&mut self.words_page, pages, "words", action);
                }
            }
            View::Restart => {
                if is("confirm-restart") {
                    self.games[self.current].restart();
                    self.mark = None;
                    self.notice = None;
                    self.view = View::Board;
                }
            }
            View::Rules => {
                let pages = context.paginate(RULES, true).len();
                Self::turn(&mut self.rules_page, pages, "rules", action);
            }
        }
    }
}

/// What is said when a first letter is asked for.
fn marked_line(word: &str) -> String {
    format!("{word} starts at the marked letter.")
}

/// What a page says where the runtime would take no picture of it.
fn undrawn(screen: ScreenBuilder) -> Screen {
    screen
        .text("The page could not be drawn. Close the app and open it again.")
        .build()
}

fn square_links(plan: &Plan) -> Vec<Link> {
    (0..SQUARES)
        .map(|cell| link(&format!("cell-{cell}"), plan.place(cell)))
        .collect()
}

impl KoboApp for WordSearch {
    fn on_start(&mut self, context: &mut Context) {
        context.set_orientation(Orientation::Portrait);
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
            } => match saved::decode(self.puzzles, &bytes) {
                Ok(record) => {
                    self.games = record.games;
                    self.current = record.current;
                    self.draft = Draft::restored(bytes, saved::LIMIT).expect("validated record");
                    self.loaded = true;
                    self.load_error = None;
                    if record.playing {
                        self.view = View::Board;
                    } else {
                        self.open_shelf(context);
                    }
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
            // With the copy made, the record is forgotten, so that opening
            // the app again finds the list and not the same failure.
            if kept {
                self.loaded = true;
                self.load_error = None;
                context.store().forget(saved::KEY);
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
        self.draft.finish(
            revision,
            if matches!(result, StoreResult::Saved { .. }) {
                Ok(())
            } else {
                Err("Storage could not be written.".into())
            },
        );
        self.pump(context);
        // An ordinary save changes nothing on the page, and drawing it again
        // would cost the panel a second refresh for every word found.
        if matches!(self.draft.status(), Status::Failed(_)) {
            self.show(context);
        }
    }

    fn on_background(&mut self, context: &mut Context) {
        self.pump(context);
    }

    fn can_suspend(&self) -> bool {
        !self.loaded || matches!(self.draft.status(), Status::Saved)
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if !self.loaded {
            if self.set_aside.action(context, action) {
                self.show(context);
            } else if action == action_id("retry-load")
                && !self.set_aside.busy()
                && self.load_error.take().is_some()
            {
                self.set_aside.clear();
                context.store().load(saved::KEY);
                self.show(context);
            }
            return;
        }
        if action == action_id("retry-save") {
            self.draft.retry();
            self.pump(context);
            self.show(context);
            return;
        }
        let before = (self.games.clone(), self.current, self.view == View::Shelf);
        self.tapped(context, action);
        if before != (self.games.clone(), self.current, self.view == View::Shelf) {
            self.save(context);
        }
        self.show(context);
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run(NAME, WordSearch::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("wordsearch: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests;
