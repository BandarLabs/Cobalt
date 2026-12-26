//! Recipe Box: recipes brought from elsewhere, read like a page and cooked a
//! step at a time.

mod amounts;
mod arrivals;
mod cooklang;
mod folds;
mod paprika;
mod place;
mod recipe;
mod screens;
mod timer;
mod webpage;

use amounts::Scale;
use arrivals::{Arrivals, Haul, News};
use folds::Folds;
use kobo_sdk::keyboard::{TextEntry, Typing};
use kobo_sdk::prelude::*;
use kobo_sdk::snapshot::{Snapshot, SnapshotEvent};
use kobo_sdk::{TaskId, TaskOutcome};
use place::{Cooking, Place, View};
use recipe::Recipe;
use std::process::ExitCode;
use std::time::{Duration, SystemTime};
use timer::Timer;

/// The recipes that come with the app, in the form the box is kept in.
const FIRST: &[u8] = include_bytes!("../data/recipes.txt");
const PLACE: &str = "place";
/// Room for the box and for the longest recipe over it.
const BOX_LIMIT: usize = recipe::MOST_BYTES + 512 * 1024;
/// How long the screen is asked to stay on after each touch of a recipe
/// being cooked. Long enough to knead, and short enough that a reader left
/// on the side is not flat by morning.
const STAY_ON: Duration = Duration::from_secs(45 * 60);

/// What the list shows, out of all there is.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
enum Only {
    #[default]
    Everything,
    Category(String),
    Words(String),
}

/// Screens reached from the list that are not worth returning to later.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Beside {
    #[default]
    Nothing,
    Categories,
    Adding,
}

// The flags are independent of one another, and most last for one tap.
#[allow(clippy::struct_excessive_bools)]
struct App {
    snapshot: Snapshot,
    recipes: Vec<Recipe>,
    /// Whether the recipes have been read, and may be written.
    ready: bool,
    /// The recipes could not be read this time.
    unread: bool,
    /// The box has changed since the save now being written.
    changed: bool,
    /// Reads the box back after sent recipes went into it.
    checking: Option<Snapshot>,
    /// Sent files whose recipes are in the box, to go once it is read back.
    settling: Vec<String>,
    place: Place,
    /// The recipe on screen and the one being cooked, in the list.
    open: Option<usize>,
    cooked: Option<usize>,
    /// The part of a step on screen, when it is too long for one.
    part: usize,
    ticks_page: usize,
    only: Only,
    /// What the list shows, as places in `recipes`.
    shown: Vec<usize>,
    list_page: usize,
    beside: Beside,
    categories_page: usize,
    help_page: usize,
    search: TextEntry,
    menu: bool,
    /// Whether the menu of servings is open.
    servings: bool,
    arrivals: Arrivals,
    coming: Option<(String, u8)>,
    /// What came of the last files sent, or went wrong with a save.
    note: Option<screens::Note>,
    removed: Option<Recipe>,
    timer: Option<Timer>,
    folds: Folds,
    /// Whether another app is on screen.
    away: bool,
}

impl Default for App {
    fn default() -> Self {
        Self {
            snapshot: new_snapshot(),
            recipes: Vec::new(),
            ready: false,
            unread: false,
            changed: false,
            checking: None,
            settling: Vec::new(),
            place: Place::default(),
            open: None,
            cooked: None,
            part: 0,
            ticks_page: 0,
            only: Only::default(),
            shown: Vec::new(),
            list_page: 0,
            beside: Beside::default(),
            categories_page: 0,
            help_page: 0,
            search: TextEntry::new(),
            menu: false,
            servings: false,
            arrivals: Arrivals::default(),
            coming: None,
            note: None,
            removed: None,
            timer: None,
            folds: Folds::default(),
            away: false,
        }
    }
}

fn new_snapshot() -> Snapshot {
    Snapshot::new("recipes").at_most(BOX_LIMIT)
}

impl App {
    fn recipe(&self) -> Option<&Recipe> {
        self.recipes.get(self.open?)
    }

    fn save_place(&self, context: &mut Context) {
        context.store().save(PLACE, self.place.encode());
    }

    /// Looks for files from the computer, once the last ones are dealt with.
    fn look(&mut self, context: &mut Context) {
        if self.settling.is_empty() {
            self.arrivals.look(context);
        }
    }

    fn save_box(&mut self, context: &mut Context) {
        if self.snapshot.busy() {
            // Written again as soon as this one is down.
            self.changed = true;
            return;
        }
        self.changed = !self.snapshot.save(context, recipe::encode(&self.recipes));
        if self.changed && self.snapshot.retryable() {
            // The last save failed. It holds this copy now, and trying again
            // is what writes it.
            self.changed = false;
            self.snapshot.retry(context);
        }
    }

    /// The recipes have changed places. Finds the ones in use again.
    fn relocate(&mut self) {
        let find = |key: &str| {
            (!key.is_empty())
                .then(|| self.recipes.iter().position(|recipe| recipe.key() == key))
                .flatten()
        };
        self.open = find(&self.place.key);
        self.cooked = self
            .place
            .cooking
            .as_ref()
            .and_then(|cooking| find(&cooking.key));
        if self.cooked.is_none() {
            self.place.cooking = None;
            self.timer = None;
        }
        if self.open.is_none() && self.place.view != View::Box {
            self.place.view = View::Box;
        }
        if self.cooked.is_none() && matches!(self.place.view, View::Step | View::Ticks) {
            self.place.view = View::Recipe;
        }
        self.folds.clear();
        self.choose();
    }

    /// Works out what the list shows.
    fn choose(&mut self) {
        let chosen = |recipe: &Recipe| match &self.only {
            Only::Everything => true,
            Only::Category(name) => recipe.categories.contains(name),
            Only::Words(words) => holds(recipe, words),
        };
        self.shown = (0..self.recipes.len())
            .filter(|at| chosen(&self.recipes[*at]))
            .collect();
        self.list_page = 0;
    }

    fn box_event(&mut self, context: &mut Context, event: Option<SnapshotEvent>) {
        match event {
            None => {}
            Some(SnapshotEvent::Loaded) => {
                let bytes = self.snapshot.bytes.take();
                let read = bytes.as_deref().and_then(recipe::decode);
                self.ready = true;
                self.unread = false;
                if let Some(recipes) = read {
                    self.recipes = recipes;
                } else {
                    // Nothing was ever saved, or it cannot be read any more.
                    // The old copy is left where it is until the next save.
                    if self.snapshot.is_published() {
                        self.note = Some(screens::Note::trouble(
                            "Your recipes were damaged and could not be read. Send them again \
                             from your computer.",
                        ));
                    }
                    self.recipes = recipe::decode(FIRST).unwrap_or_default();
                    self.save_box(context);
                }
                self.relocate();
                self.look(context);
                self.draw(context);
            }
            Some(SnapshotEvent::Saved) => {
                // The recipes themselves are kept, so this copy need not be.
                self.snapshot.bytes = None;
                if self.changed {
                    self.save_box(context);
                } else if !self.settling.is_empty() {
                    let checking = new_snapshot();
                    checking.start(context);
                    self.checking = Some(checking);
                }
            }
            Some(SnapshotEvent::Failed) => {
                if self.ready {
                    self.note = Some(screens::Note {
                        trouble: true,
                        words: "Your recipes could not be saved. The reader may be out of room."
                            .to_owned(),
                        action: Some(("save-again", "Try again")),
                    });
                } else {
                    self.unread = true;
                }
                self.draw(context);
            }
        }
    }

    /// The box has been read back after a save. Only now can the files the
    /// new recipes came in be deleted.
    fn checked(&mut self, context: &mut Context, event: Option<SnapshotEvent>) {
        let Some(event) = event else { return };
        let whole = event == SnapshotEvent::Loaded
            && self
                .checking
                .take()
                .is_some_and(|checking| checking.bytes.is_some());
        self.checking = None;
        let files = std::mem::take(&mut self.settling);
        if whole {
            for file in files {
                context.shelf().remove(&file);
            }
        }
    }

    fn take_in(&mut self, context: &mut Context, haul: Haul) {
        self.coming = None;
        let found = haul.recipes.len();
        let left_out = recipe::merge(&mut self.recipes, haul.recipes);
        let added = found - left_out;
        let mut words = Vec::new();
        if added > 0 {
            words.push(format!("Added {}.", screens::recipes(added)));
        }
        if left_out > 0 {
            words.push(format!(
                "There was no room for {}. Remove some and send the file again.",
                screens::recipes(left_out)
            ));
        }
        // A few are enough to act on, and a page of them hides the list.
        words.extend(haul.refused.iter().take(2).cloned());
        if haul.refused.len() > 2 {
            words.push(format!(
                "{} other files could not be read.",
                haul.refused.len() - 2
            ));
        }
        self.note = Some(screens::Note {
            trouble: added == 0 || left_out > 0 || !haul.refused.is_empty(),
            words: words.join(" "),
            action: None,
        });
        self.settling.extend(haul.files);
        self.relocate();
        self.save_box(context);
        self.save_place(context);
    }

    fn open_recipe(&mut self, context: &mut Context, at: usize) {
        let Some(recipe) = self.recipes.get(at) else {
            return;
        };
        let key = recipe.key();
        self.place.scale = self
            .place
            .cooking
            .as_ref()
            .filter(|cooking| cooking.key == key)
            .map(|cooking| cooking.scale)
            .unwrap_or_default();
        self.place.key = key;
        self.place.view = View::Recipe;
        self.place.page = 0;
        self.open = Some(at);
        self.save_place(context);
    }

    fn cook(&mut self, context: &mut Context) {
        let Some(at) = self.open else { return };
        if self.cooked != Some(at) {
            self.place.cooking = Some(Cooking {
                key: self.place.key.clone(),
                scale: self.place.scale,
                ..Cooking::default()
            });
            self.cooked = Some(at);
            self.timer = None;
        }
        self.part = 0;
        self.ticks_page = 0;
        self.place.view = View::Step;
        self.save_place(context);
    }

    fn finish(&mut self, context: &mut Context) {
        self.place.cooking = None;
        self.cooked = None;
        self.timer = None;
        self.place.view = View::Box;
        context.device().allow_sleep();
        self.save_place(context);
    }

    fn remove(&mut self, context: &mut Context) {
        let Some(at) = self.open.filter(|at| *at < self.recipes.len()) else {
            return;
        };
        let recipe = self.recipes.remove(at);
        self.note = Some(screens::Note {
            trouble: false,
            words: format!("Removed {}.", kobo_sdk::drawable(&recipe.title)),
            action: Some(("put-back", "Undo")),
        });
        self.removed = Some(recipe);
        self.place.view = View::Box;
        self.relocate();
        self.save_box(context);
        self.save_place(context);
    }

    fn put_back(&mut self, context: &mut Context) {
        if let Some(recipe) = self.removed.take() {
            recipe::merge(&mut self.recipes, vec![recipe]);
            self.relocate();
            self.save_box(context);
        }
    }

    fn set_scale(&mut self, context: &mut Context, scale: Scale) {
        self.place.scale = scale;
        if let Some(cooking) = &mut self.place.cooking {
            if cooking.key == self.place.key {
                cooking.scale = scale;
            }
        }
        self.folds.clear();
        self.save_place(context);
    }

    /// One page on or back, whatever is on screen.
    fn turn(&mut self, context: &mut Context, forward: bool) {
        let along = |at: usize, count: usize| {
            if forward {
                (at + 1).min(count.saturating_sub(1))
            } else {
                at.saturating_sub(1)
            }
        };
        match (self.beside, self.place.view) {
            (Beside::Adding, _) => {
                self.help_page = along(self.help_page, self.folds.pages());
            }
            (Beside::Categories, _) => {
                self.categories_page = along(self.categories_page, self.folds.pages());
            }
            (Beside::Nothing, View::Box) => {
                self.list_page = along(self.list_page, self.folds.pages());
            }
            (Beside::Nothing, View::Recipe) => {
                self.place.page = along(self.place.page, self.folds.pages());
                self.save_place(context);
            }
            (Beside::Nothing, View::Ticks) => {
                self.ticks_page = along(self.ticks_page, self.folds.pages());
            }
            (Beside::Nothing, View::Step) => self.turn_step(context, forward),
        }
    }

    fn turn_step(&mut self, context: &mut Context, forward: bool) {
        let steps = self.recipe().map_or(0, |recipe| recipe.steps.len());
        let parts = self.folds.pages();
        let Some(cooking) = &mut self.place.cooking else {
            return;
        };
        if forward && self.part + 1 < parts {
            self.part += 1;
            return;
        }
        if !forward && self.part > 0 {
            self.part -= 1;
            return;
        }
        let step = if forward {
            (cooking.step + 1).min(steps.saturating_sub(1))
        } else {
            cooking.step.saturating_sub(1)
        };
        if step != cooking.step {
            cooking.step = step;
            // Back to the start of a long step, where its amounts are.
            self.part = 0;
            self.save_place(context);
        }
    }

    fn back(&mut self, context: &mut Context) {
        if self.menu || self.servings {
            self.menu = false;
            self.servings = false;
        } else if self.beside != Beside::Nothing {
            self.beside = Beside::Nothing;
        } else {
            match self.place.view {
                View::Step | View::Ticks => {
                    // Cooking goes on. The list and the recipe both say so.
                    self.place.view = View::Recipe;
                    self.place.page = 0;
                    context.device().allow_sleep();
                    self.save_place(context);
                }
                View::Recipe => {
                    self.place.view = View::Box;
                    self.save_place(context);
                }
                View::Box => {
                    self.only = Only::Everything;
                    self.choose();
                }
            }
        }
    }

    fn act_on_box(&mut self, context: &mut Context, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        if is("put-back") {
            self.put_back(context);
            return;
        }
        self.removed = None;
        if is("search") {
            self.search.open();
        } else if is("categories") {
            self.beside = Beside::Categories;
            self.categories_page = 0;
        } else if is("add") {
            self.beside = Beside::Adding;
            self.help_page = 0;
        } else if is("resume") {
            if let Some(cooking) = &self.place.cooking {
                self.place.key.clone_from(&cooking.key);
                self.place.scale = cooking.scale;
                self.open = self.cooked;
                self.cook(context);
            }
        } else if self.beside == Beside::Categories {
            let chosen = self
                .category_counts()
                .into_iter()
                .enumerate()
                .find(|(at, _)| is(&format!("category-{at}")));
            if let Some((_, (name, _))) = chosen {
                self.only = Only::Category(name);
                self.beside = Beside::Nothing;
                self.choose();
            }
        } else if let Some(at) = self
            .shown
            .iter()
            .copied()
            .find(|at| is(&format!("recipe-{at}")))
        {
            self.open_recipe(context, at);
        }
    }

    fn act_on_recipe(&mut self, context: &mut Context, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        if is("cook") {
            self.cook(context);
        } else if is("steps") {
            self.place.view = View::Step;
            self.save_place(context);
        } else if is("ingredients") {
            self.place.view = View::Ticks;
            self.ticks_page = 0;
            self.save_place(context);
        } else if is("finish") {
            self.finish(context);
        } else if is("start-timer") {
            let step = self
                .place
                .cooking
                .as_ref()
                .map_or(0, |cooking| cooking.step);
            let minutes = self
                .recipe()
                .and_then(|recipe| recipe.steps.get(step))
                .and_then(screens::step_minutes);
            if let Some(minutes) = minutes {
                let now = SystemTime::now();
                let mut timer = Timer::new(minutes, step, now);
                timer.arm(context, now);
                self.timer = Some(timer);
            }
        } else if is("stop-timer") {
            self.timer = None;
        } else if self.place.view == View::Ticks {
            let count = self.recipe().map_or(0, |recipe| recipe.ingredients.len());
            let ticked = (0..count).find(|at| is(&format!("tick-{at}")));
            if let (Some(at), Some(cooking)) = (ticked, &mut self.place.cooking) {
                if !cooking.ticked.remove(&at) {
                    cooking.ticked.insert(at);
                }
                self.save_place(context);
            }
        }
    }

    /// Every category, in order, with how many recipes are in it.
    fn category_counts(&self) -> Vec<(String, usize)> {
        let mut counts = std::collections::BTreeMap::new();
        for category in self.recipes.iter().flat_map(|recipe| &recipe.categories) {
            *counts
                .entry((category.to_lowercase(), category.clone()))
                .or_insert(0) += 1;
        }
        counts
            .into_iter()
            .map(|((_, name), count)| (name, count))
            .collect()
    }

    fn draw(&mut self, context: &mut Context) {
        let cooking = self.beside == Beside::Nothing
            && matches!(self.place.view, View::Step | View::Ticks)
            && !self.unread;
        if cooking {
            // Asked again with every screen, so that it lasts from the last
            // touch and not from the first.
            context.device().keep_awake(STAY_ON);
        }
        let screen = self.screen(context);
        context.set_screen(screen);
    }
}

/// Whether every word is somewhere in the title, the categories or the
/// ingredients.
fn holds(recipe: &Recipe, words: &str) -> bool {
    let mut text = recipe.title.to_lowercase();
    for line in recipe
        .categories
        .iter()
        .chain(recipe.ingredients.iter().map(|ingredient| &ingredient.text))
    {
        text.push('\n');
        text.push_str(&line.to_lowercase());
    }
    words
        .split_whitespace()
        .all(|word| text.contains(&word.to_lowercase()))
}

impl KoboApp for App {
    fn on_start(&mut self, context: &mut Context) {
        context.set_screen(
            ScreenBuilder::new("recipebox-start")
                .top_bar("Recipe Box")
                .build(),
        );
        // The place first, so it is known by the time the recipes are.
        context.store().load(PLACE);
        self.snapshot.start(context);
    }

    fn on_foreground(&mut self, context: &mut Context) {
        self.away = false;
        if self.ready {
            self.look(context);
            if let Some(timer) = &mut self.timer {
                timer.arm(context, SystemTime::now());
            }
            self.draw(context);
        }
    }

    fn on_resume(&mut self, context: &mut Context) {
        self.on_foreground(context);
    }

    fn on_background(&mut self, context: &mut Context) {
        self.away = true;
        context.device().allow_sleep();
        self.removed = None;
        if self.note.as_ref().is_some_and(|note| !note.trouble) {
            self.note = None;
        }
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if self.unread {
            if action == action_id("retry") {
                self.snapshot = new_snapshot();
                self.snapshot.start(context);
            }
            return;
        }
        if !self.ready {
            return;
        }
        if let Some(typing) = self.search.handle(action) {
            if let Typing::Submitted(words) = typing {
                self.only = Only::Words(words);
                self.choose();
            }
            self.draw(context);
            return;
        }
        let is = |name: &str| action == action_id(name);
        if is("save-again") {
            self.note = None;
            self.snapshot.retry(context);
        } else if is("page-next") || is("page-previous") {
            self.turn(context, is("page-next"));
        } else if action == ActionId::BACK {
            self.back(context);
        } else if is("more") {
            self.menu = !self.menu;
        } else if is("servings") {
            self.servings = !self.servings;
        } else if std::mem::take(&mut self.menu) {
            if is("remove") {
                self.remove(context);
            }
        } else if std::mem::take(&mut self.servings) {
            let chosen = self.recipe().and_then(|recipe| {
                screens::scales(recipe)
                    .into_iter()
                    .enumerate()
                    .find(|(at, _)| is(&format!("scale-{at}")))
            });
            if let Some((_, (_, scale))) = chosen {
                self.set_scale(context, scale);
            }
        } else {
            self.note = None;
            if self.place.view == View::Box {
                self.act_on_box(context, action);
            } else {
                self.act_on_recipe(context, action);
            }
        }
        self.draw(context);
    }

    fn on_page_turn(&mut self, context: &mut Context, forward: bool) {
        if self.ready && !self.unread && !self.search.is_open() {
            self.turn(context, forward);
            self.draw(context);
        }
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if let Some(checking) = self.checking.as_mut().filter(|own| own.key == key) {
            let event = checking.stored(context, &result);
            self.checked(context, event);
        } else if self.snapshot.key == key {
            let event = self.snapshot.stored(context, &result);
            self.box_event(context, event);
        } else if key == PLACE {
            if let StoreResult::Loaded {
                value: Some(value), ..
            } = result
            {
                self.place = Place::decode(&value);
            }
        }
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if self.snapshot.key == key {
            let event = self.snapshot.stored(context, &result);
            self.box_event(context, event);
        }
    }

    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        if let Some(checking) = self.checking.as_mut().filter(|own| own.owns_file(name)) {
            let event = checking.shelf(context, &result);
            self.checked(context, event);
        } else if self.snapshot.owns_file(name) {
            let event = self.snapshot.shelf(context, &result);
            self.box_event(context, event);
        } else if self.arrivals.owns(name) {
            match self.arrivals.advance(context, &result) {
                None => return,
                Some(News::Reading(title, percent)) => {
                    // In quarters. Every change is a refresh of the panel,
                    // and each costs more than the reading does.
                    let said = self.coming.as_ref().map(|(_, percent)| *percent);
                    if said.is_some_and(|said| said / 25 == percent / 25) {
                        return;
                    }
                    self.coming = Some((title, percent));
                }
                Some(News::Finished(haul)) => self.take_in(context, haul),
            }
            // A page being read or cooked from is not redrawn for this. A
            // recipe that has just been replaced under it is.
            if self.place.view == View::Box || self.coming.is_none() {
                self.draw(context);
            }
        }
    }

    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        let Some(timer) = &mut self.timer else { return };
        if !timer.ticked(task) || matches!(outcome, TaskOutcome::Cancelled) {
            return;
        }
        timer.arm(context, SystemTime::now());
        // The recipe page does not mention the timer.
        if !self.away && self.place.view != View::Recipe && self.beside == Beside::Nothing {
            self.draw(context);
        }
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run("recipebox", App::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kobo-recipebox: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests;
