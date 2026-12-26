//! Seven Letters: make words from seven letters, always using the middle one or
//! using each of them once.
mod art;
mod comb;
mod game;
mod half;
mod ink;
mod recover;
mod saved;
mod sheet;
mod stick;
#[cfg(test)]
mod tests;
mod view;

use game::{Outcome, Way, LETTERS, WAYS};
use half::Half;
use kobo_sdk::game::{Menu, Tap};
use kobo_sdk::{action_id, ActionId, Context, KoboApp, Screen, ScreenBuilder, StoreResult};
use std::process::ExitCode;
use view::WordList;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum View {
    #[default]
    Play,
    Rules,
    Puzzles,
    List,
    ShowAll,
    Clear,
}

struct SevenLetters {
    /// The way on the page, which is the one the app opens with next time.
    way: Way,
    /// Whether the way played last has been read, so that the other one is
    /// never shown first and then taken away.
    placed: bool,
    halves: [Half; WAYS],
    view: View,
    menu: Menu,
    list: WordList,
    rules_page: usize,
    puzzles_page: usize,
}

impl Default for SevenLetters {
    fn default() -> Self {
        Self {
            way: Way::Middle,
            placed: false,
            halves: Way::ALL.map(Half::new),
            view: View::Play,
            menu: Menu::default(),
            list: WordList::default(),
            rules_page: 0,
            puzzles_page: 0,
        }
    }
}

impl SevenLetters {
    fn half(&self) -> &Half {
        &self.halves[self.way as usize]
    }

    fn half_mut(&mut self) -> &mut Half {
        &mut self.halves[self.way as usize]
    }

    fn rules_text(&self) -> String {
        view::rules_text(self.way, self.half().puzzles.len())
    }

    fn rules_screen(&self, context: &Context) -> Screen {
        let pages = context.paginate(&self.rules_text(), false);
        let page = self.rules_page.min(pages.len().saturating_sub(1));
        let position = (pages.len() > 1).then_some((page, pages.len()));
        view::rules(
            pages.get(page).map(Vec::as_slice).unwrap_or_default(),
            position,
        )
    }

    fn unreadable_screen(&self, context: &Context) -> Screen {
        let bar = || ScreenBuilder::new("honeycomb").top_bar("Seven Letters");
        let half = self.half();
        let Some(error) = half.load_error.as_ref().filter(|_| self.placed) else {
            return bar().text("Opening your puzzle…").build();
        };
        half.set_aside.screen(
            // The other way has a record of its own and can still be played.
            || view::ways(bar(), &context.metrics(), self.way),
            &context.metrics(),
            error,
            &recover::Wording {
                title: "Cannot open your puzzles",
                kept: "Your saved puzzles have been kept.",
                explain:
                    "A copy of these puzzles stays on the Kobo, and you start again at puzzle 1.",
            },
        )
    }

    fn screen(&mut self, context: &mut Context) -> Screen {
        if !self.placed || !self.half().loaded {
            return self.unreadable_screen(context);
        }
        let (metrics, menu) = (context.metrics(), self.menu);
        let half = &mut self.halves[self.way as usize];
        match self.view {
            View::Play if half.finished() => half.page(metrics, menu).finished(context),
            View::Play => {
                let plan = half.plan(metrics);
                half.page(metrics, menu).screen(context, &plan)
            }
            View::Rules => self.rules_screen(context),
            View::Puzzles => view::puzzles(context, &half.game, &half.puzzles, self.puzzles_page),
            View::List => self.list.screen(half.game.progress().started()),
            View::ShowAll => {
                let progress = half.game.progress();
                let left = half.puzzle().needed.len() - progress.found.len() - progress.shown.len();
                let words = if left == 1 {
                    "The word still missing is".to_owned()
                } else {
                    format!("The {left} words still missing are")
                };
                view::question(
                    "Show all words?",
                    &format!("{words} filled in and the puzzle ends. This cannot be undone."),
                    ("confirm-show-all", "Show all words"),
                )
            }
            View::Clear => view::question(
                "Clear this puzzle?",
                &format!(
                    "The words found in puzzle {} are forgotten. This cannot be undone.",
                    half.game.puzzle + 1
                ),
                ("confirm-clear", "Clear puzzle"),
            ),
        }
    }

    fn show(&mut self, context: &mut Context) {
        let screen = self.screen(context);
        context.set_screen(screen);
    }

    fn open(&mut self, puzzle: usize) {
        self.half_mut().open(puzzle);
        self.view = View::Play;
    }

    fn open_next(&mut self) {
        let half = self.half();
        self.open(half.game.next(&half.puzzles));
    }

    /// Goes to the other way, whose page is as it was left. A word in hand here
    /// waits in memory and is written with the rest when the owner leaves.
    fn go(&mut self, context: &mut Context, way: Way) {
        if way != self.way {
            self.way = way;
            self.view = View::Play;
            // If this fails the app opens with the other way next time, which
            // is not worth a message.
            context.store().save(saved::LAST, saved::key(way));
        }
    }

    /// Reads a tap on the letters. Nothing found has changed, so nothing is
    /// written: the word in hand is saved when the owner leaves.
    fn letter_action(&mut self, action: ActionId) {
        let is = |name: String| action == action_id(&name);
        let half = self.half_mut();
        if let Some(place) = (0..LETTERS).find(|place| is(format!("tile-{place}"))) {
            half.game.take(place);
        } else if let Some(position) =
            (0..half.game.typed.len()).find(|position| is(format!("word-{position}")))
        {
            half.game.put_back(position);
        } else if action == action_id("erase") {
            half.game.erase();
        } else {
            return;
        }
        // An answer is for the word it was given to.
        if half.notice != view::START {
            half.notice.clear();
        }
    }

    /// A tap on the playing page that the shared controls did not take.
    /// Returns whether there is something to save.
    fn play_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        let is = |name: &str| action == action_id(name);
        let half = &mut self.halves[self.way as usize];
        if is("retry-save") {
            half.retry_save(context);
        } else if is("puzzles") {
            let count = view::shelf(&context.metrics(), self.way).count;
            self.puzzles_page = half.game.puzzle / count;
            self.view = View::Puzzles;
        } else if is("list") {
            self.list = WordList::new(half.puzzle(), half.game.progress(), &context.metrics());
            self.view = View::List;
        } else if half.finished() {
            if is("next") {
                self.open_next();
                return true;
            }
        } else if is("enter") {
            let outcome = half.game.enter(&half.puzzles);
            if let Outcome::Found(index) = outcome {
                half.newest = Some(index);
            }
            half.notice = view::answer(&outcome, half.puzzle());
            return true;
        } else if is("shuffle") {
            half.game.shuffle(&half.puzzles);
            return true;
        } else if is("show-word") {
            if let Some(index) = half.game.show_word(&half.puzzles) {
                half.notice = format!("Filled in: {}", half.puzzle().needed[index]);
            }
            return true;
        } else if is("hints") {
            half.game.hints = !half.game.hints;
            return true;
        } else if is("show-all") {
            self.view = View::ShowAll;
        } else {
            self.letter_action(action);
        }
        false
    }

    /// A tap on any page but the playing one. Returns whether to save.
    fn away_action(&mut self, context: &Context, action: ActionId) -> bool {
        let is = |name: &str| action == action_id(name);
        if is("play") || action == ActionId::BACK {
            self.view = View::Play;
            return false;
        }
        match self.view {
            View::Rules => {
                let last = context.paginate(&self.rules_text(), false).len().max(1) - 1;
                if is("rules-next") {
                    self.rules_page = (self.rules_page + 1).min(last);
                } else if is("rules-previous") {
                    self.rules_page = self.rules_page.min(last).saturating_sub(1);
                }
            }
            View::Puzzles => {
                let count = self.half().puzzles.len();
                let last = (count - 1) / view::shelf(&context.metrics(), self.way).count;
                if is("puzzles-next") {
                    self.puzzles_page = (self.puzzles_page + 1).min(last);
                } else if is("puzzles-previous") {
                    self.puzzles_page = self.puzzles_page.saturating_sub(1);
                } else if let Some(puzzle) =
                    (0..count).find(|puzzle| action == action_id(&format!("puzzle-{puzzle}")))
                {
                    self.open(puzzle);
                    return true;
                }
            }
            View::List => {
                if is("list-next") {
                    self.list.turn(true);
                } else if is("list-previous") {
                    self.list.turn(false);
                } else if is("clear") && self.half().game.progress().started() {
                    self.view = View::Clear;
                }
            }
            View::ShowAll if is("confirm-show-all") => {
                let half = self.half_mut();
                half.game.show_all(&half.puzzles);
                self.view = View::Play;
                return true;
            }
            View::Clear if is("confirm-clear") => {
                let half = self.half_mut();
                half.game.clear();
                half.quiet();
                self.view = View::Play;
                return true;
            }
            _ => {}
        }
        false
    }
}

impl KoboApp for SevenLetters {
    fn on_start(&mut self, context: &mut Context) {
        context.store().load(saved::LAST);
        for half in &self.halves {
            context.store().load(half.key());
        }
        self.show(context);
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key == saved::LAST {
            if let StoreResult::Loaded {
                value: Some(bytes), ..
            } = result
            {
                self.way = saved::last_way(&bytes).unwrap_or(self.way);
            }
            self.placed = true;
            // The records come after this one, and each shows its own page.
            if !self.half().loaded && self.half().load_error.is_none() {
                return;
            }
        } else {
            let way = self.way;
            let Some(half) = self
                .halves
                .iter_mut()
                .find(|half| half.key() == key && !half.loaded)
            else {
                return;
            };
            half.on_load(result);
            if half.game.way != way || !self.placed {
                return;
            }
        }
        self.show(context);
    }

    fn on_store(&mut self, context: &mut Context, result: StoreResult) {
        // Both ways may be waiting for the list of records, and are answered in
        // turn.
        let taken = self.halves.iter_mut().any(|half| {
            let key = half.key();
            half.set_aside.on_keys(context, key, result.clone())
        });
        if taken {
            self.show(context);
        }
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        let mut changed = false;
        for half in &mut self.halves {
            changed |= half.on_save(context, key, &result) && half.game.way == self.way;
        }
        if changed {
            self.show(context);
        }
    }

    fn on_background(&mut self, context: &mut Context) {
        for half in self.halves.iter_mut().filter(|half| half.loaded) {
            half.save(context);
        }
    }

    fn can_suspend(&self) -> bool {
        self.halves.iter().all(Half::kept)
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if !self.placed {
            return;
        }
        let named = |(_, name): &(Way, &str)| action == action_id(name);
        if let Some((way, _)) = view::WAYS.into_iter().find(named) {
            self.menu.close();
            self.go(context, way);
            self.show(context);
            return;
        }
        let half = self.half_mut();
        if !half.loaded {
            if half.set_aside.action(context, action) {
                self.show(context);
            } else if action == action_id("retry-load")
                && !half.set_aside.busy()
                && half.load_error.take().is_some()
            {
                half.set_aside.clear();
                context.store().load(half.key());
                self.show(context);
            }
            return;
        }
        let changed = if self.view == View::Play {
            match self.menu.read(action) {
                Some(Tap::Rules) => {
                    self.rules_page = 0;
                    self.view = View::Rules;
                    false
                }
                Some(Tap::NewGame) => {
                    self.open_next();
                    true
                }
                // There is no Undo at the foot of this game: Erase and the
                // word's own letters take back anything that can be.
                Some(Tap::Menu | Tap::Undo) => false,
                None => self.play_action(context, action),
            }
        } else {
            self.away_action(context, action)
        };
        if changed {
            self.half_mut().save(context);
        }
        self.show(context);
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run("honeycomb", SevenLetters::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("honeycomb: {error}");
            ExitCode::FAILURE
        }
    }
}
