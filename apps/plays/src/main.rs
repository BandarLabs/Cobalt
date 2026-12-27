//! Plays: read a play by part, and learn the lines.

mod bills;
mod edition;
mod fetch;
mod finds;
mod foreign;
mod hall;
mod ink;
mod learn;
mod library;
mod page;
mod press;
mod rehearse;
mod saved;
mod screens;
mod script;
mod sent;
#[cfg(test)]
mod tests;
mod theatre;
#[cfg(test)]
mod theatre_tests;

use fetch::{Fetch, Progress};
use hall::Shelf;
use kobo_sdk::prelude::*;
use kobo_sdk::{BannerLevel, DisplayMetrics, TaskId, TaskOutcome};
use kobo_ui::TextScale;
use learn::Step;
use page::{Page, Pager, View};
use rehearse::Shown;
use saved::Saved;
use script::Script;
use sent::{Desk, Outcome};
use std::collections::BTreeSet;
use std::process::ExitCode;
use theatre::{Asked, Piece, Taps};

/// A play that comes with the app.
struct Bundled {
    id: &'static str,
    title: &'static str,
    text: &'static str,
}

static BUNDLED: [Bundled; 6] = [
    Bundled {
        id: "hamlet",
        title: "Hamlet",
        text: include_str!("../plays/hamlet.play"),
    },
    Bundled {
        id: "dream",
        title: "A Midsummer Night’s Dream",
        text: include_str!("../plays/dream.play"),
    },
    Bundled {
        id: "earnest",
        title: "The Importance of Being Earnest",
        text: include_str!("../plays/earnest.play"),
    },
    Bundled {
        id: "windermere",
        title: "Lady Windermere’s Fan",
        text: include_str!("../plays/windermere.play"),
    },
    Bundled {
        id: "ghosts",
        title: "Ghosts",
        text: include_str!("../plays/ghosts.play"),
    },
    Bundled {
        id: "hedda",
        title: "Hedda Gabler",
        text: include_str!("../plays/hedda.play"),
    },
];

/// More words than any one stretch of a speech has.
const MOST_WORDS: usize = 200;

/// The most a play on the shelf may be, which is what `script.rs` reads.
const MAX_PLAY: usize = script::MAX_SCRIPT;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Route {
    /// The front of the theatre.
    #[default]
    Library,
    Shelf(Shelf),
    /// Plays by the people there are for them.
    Company,
    Authors,
    /// Everything that opens without a network.
    Mine,
    Duets,
    Speeches,
    /// One scene for two, or one speech.
    Piece,
    /// The title page of a play, where a part is taken.
    Bill,
    /// How to put another play on the reader.
    Add,
    Opening,
    Script,
    Scenes,
    Learn,
}

/// What is wanted of a play that is being opened.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
enum Wish {
    /// To go on where it was left.
    #[default]
    Resume,
    /// To see who is in it.
    Bill,
    Part(String),
    /// To read one stretch of it, or to learn what one part says there.
    Piece {
        start: u32,
        end: u32,
        part: Option<String>,
    },
}

/// A play that is open.
struct Open {
    id: String,
    script: Script,
}

/// Lines being learned.
#[derive(Debug, Default)]
struct Session {
    /// The scene they are from. None when they are the ones marked to go
    /// over again, which come from anywhere in the play.
    scene: Option<usize>,
    /// The bytes of the play they are from, when they are one scene for two
    /// or one speech and not a whole scene.
    range: Option<(u32, u32)>,
    steps: Vec<Step>,
    index: usize,
    shown: Shown,
    /// The words that were uncovered one at a time.
    uncovered: BTreeSet<usize>,
}

impl Session {
    /// Goes to a line, with its words covered.
    fn turn_to(&mut self, index: usize) {
        self.index = index;
        self.shown = Shown::Covered;
        self.uncovered.clear();
    }

    fn is_covered(&self) -> bool {
        self.shown != Shown::All
    }
}

/// What is known of the places saved last time.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Memory {
    /// Not read yet. Nothing is written before it is, or a slow store would
    /// be answered with an empty list.
    #[default]
    Awaited,
    /// Read, and written again at every change.
    Kept,
    /// Could not be read, and is left as it is rather than written over.
    Unreadable,
}

#[derive(Default)]
struct Plays {
    saved: Saved,
    memory: Memory,
    route: Route,
    open: Option<Open>,
    /// Where Back leads, the nearest last, with the page each list was on.
    trail: Vec<(Route, usize)>,
    /// The play being read from the shelf, or on its way from Project
    /// Gutenberg.
    fetching: Option<(String, ShelfDownload)>,
    coming: Option<Fetch>,
    /// A play that came and is being put on the shelf.
    keeping: Option<(String, ShelfUpload)>,
    wish: Wish,
    press: press::Press,
    taps: Taps,
    asked: Asked,
    /// The play whose title page is shown, and the stretch of one that is.
    subject: String,
    piece: Option<Piece>,
    page: Page,
    menu: bool,
    asking: bool,
    /// Whether the parts were opened on the way to learning one.
    then_learn: bool,
    session: Option<Session>,
    list_page: usize,
    desk: Desk,
    notice: Option<(BannerLevel, String)>,
}

impl Plays {
    fn save(&self, context: &mut Context) {
        if self.memory == Memory::Kept {
            context.store().save(saved::KEY, self.saved.encode());
        }
    }

    fn scale(&self) -> TextScale {
        self.saved.scale
    }

    /// The panel with the type at the size chosen for plays.
    fn metrics(&self, context: &Context) -> DisplayMetrics {
        context.metrics_at(self.scale())
    }

    fn title_of(&self, id: &str) -> String {
        let own = self.saved.shelf.iter().find(|own| own.id == id);
        own.map_or_else(
            || library::find(id).map_or_else(String::new, |play| play.title.to_owned()),
            |own| own.title.clone(),
        )
    }

    fn is_own(&self, id: &str) -> bool {
        self.saved.shelf.iter().any(|own| own.id == id)
    }

    fn is_kept(&self, id: &str) -> bool {
        self.saved.kept.iter().any(|kept| kept == id)
    }

    /// Goes to a page and remembers the one it was reached from.
    fn go(&mut self, route: Route) {
        if self.route != Route::Opening && self.route != route {
            self.trail.push((self.route, self.list_page));
        }
        self.list_page = 0;
        self.route = route;
    }

    /// Goes back to the page this one was reached from.
    fn return_to_last(&mut self) {
        let (route, page) = self.trail.pop().unwrap_or_default();
        self.route = route;
        self.list_page = page;
    }

    /// Opens a play from wherever it is: this app, the shelf, or Project
    /// Gutenberg.
    fn choose(&mut self, context: &mut Context, id: &str, wish: Wish) {
        self.notice = None;
        self.menu = false;
        self.session = None;
        self.wish = wish;
        if self.open.as_ref().is_some_and(|open| open.id == id) {
            self.arrive(context);
            return;
        }
        if let Some(play) = BUNDLED.iter().find(|play| play.id == id) {
            self.opened(context, id, Script::parse(play.text));
            return;
        }
        self.go(Route::Opening);
        let known = library::find(id);
        if known.is_some() && !self.is_kept(id) {
            self.bring(context, id);
            return;
        }
        let name = known.map_or_else(|| id.to_owned(), library::Play::shelf_name);
        let mut download = ShelfDownload::new(&name).at_most(MAX_PLAY);
        download.start(context);
        self.fetching = Some((id.to_owned(), download));
    }

    /// Asks Project Gutenberg for a play.
    fn bring(&mut self, context: &mut Context, id: &str) {
        if let Some(play) = library::find(id) {
            let mut fetch = Fetch::new(play);
            fetch.start(context);
            self.coming = Some(fetch);
        }
    }

    fn opened(&mut self, context: &mut Context, id: &str, script: Result<Script, String>) {
        let script = match script {
            Ok(script) => script,
            Err(reason) => {
                self.saved.open = None;
                self.trail.clear();
                self.route = Route::Library;
                self.notice = Some((
                    BannerLevel::Error,
                    format!("{} could not be opened. {reason}", self.title_of(id)),
                ));
                return;
            }
        };
        if let Some(place) = self.saved.places.iter_mut().find(|place| place.id == id) {
            place.fit(script.size());
            if script.part_named(&place.part).is_none() {
                place.part.clear();
                place.view = View::Whole;
            }
        }
        self.open = Some(Open {
            id: id.to_owned(),
            script,
        });
        self.arrive(context);
    }

    /// Does what was wanted of the play that is now open.
    fn arrive(&mut self, context: &mut Context) {
        let Some(open) = &self.open else {
            return;
        };
        let (id, size) = (open.id.clone(), open.script.size());
        let wish = std::mem::take(&mut self.wish);
        if wish == Wish::Bill {
            self.subject = id;
            self.go(Route::Bill);
            return;
        }
        self.saved.open = Some(id.clone());
        self.saved.last = Some(id.clone());
        let place = self.saved.place_mut(&id);
        place.size = size;
        let (learning, range) = (place.learning, place.range);
        // A part taken from the menu of the script goes back to the script,
        // and not to a title page over it.
        if self.trail.iter().any(|(route, _)| *route == Route::Script) {
            while self
                .trail
                .pop()
                .is_some_and(|(route, _)| route != Route::Script)
            {}
            self.list_page = 0;
            self.route = Route::Script;
        } else {
            self.go(Route::Script);
        }
        match wish {
            Wish::Bill => {}
            Wish::Resume => {
                self.turn_to(context, None);
                match (learning, range) {
                    (Some(at), Some(range)) => self.learn_range(context, range, at),
                    (Some(at), None) => self.learn_from(context, at),
                    (None, _) => {}
                }
            }
            Wish::Part(name) => {
                let part = open_part(self.open.as_ref(), &name);
                self.choose_part(context, part);
            }
            Wish::Piece { start, end, part } => {
                if let Some(name) = part {
                    let part = open_part(self.open.as_ref(), &name);
                    self.choose_part(context, part);
                    self.learn_range(context, (start, end), start);
                } else {
                    self.turn_to(context, Some(start));
                }
            }
        }
        self.save(context);
    }

    /// The part chosen in the open play.
    fn part(&self) -> Option<u16> {
        let open = self.open.as_ref()?;
        let place = self.saved.place(&open.id)?;
        open.script.part_named(&place.part)
    }

    fn view(&self) -> View {
        self.open
            .as_ref()
            .and_then(|open| self.saved.place(&open.id))
            .map_or(View::Whole, |place| place.view)
    }

    fn at(&self) -> u32 {
        self.open
            .as_ref()
            .and_then(|open| self.saved.place(&open.id))
            .map_or(0, |place| place.at)
    }

    /// Fills the page at the saved place, or at `at`.
    fn turn_to(&mut self, context: &Context, at: Option<u32>) {
        let from = at.unwrap_or_else(|| self.at());
        self.fill(context, from, None);
    }

    fn fill(&mut self, context: &Context, from: u32, until: Option<u32>) {
        let metrics = self.metrics(context);
        let (part, view) = (self.part(), self.view());
        let Some(open) = &self.open else {
            return;
        };
        let (from, page) = Pager::with(&open.script, part, view, metrics, |pager| {
            let from = pager.settle(from);
            (from, pager.page(from, until))
        });
        self.page = page;
        let id = open.id.clone();
        self.saved.place_mut(&id).at = from;
    }

    fn next_page(&mut self, context: &Context) -> bool {
        let Some(next) = self.page.next else {
            return false;
        };
        self.fill(context, next, None);
        true
    }

    fn previous_page(&mut self, context: &Context) -> bool {
        let from = self.at();
        let metrics = self.metrics(context);
        let (part, view) = (self.part(), self.view());
        let Some(open) = &self.open else {
            return false;
        };
        let before = Pager::with(&open.script, part, view, metrics, |pager| {
            pager.before_page(from)
        });
        if before >= from {
            return false;
        }
        self.fill(context, before, Some(from));
        true
    }

    /// Starts on the lines of the scene that holds `at`, or of the next scene
    /// this part speaks in.
    fn learn_from(&mut self, context: &mut Context, at: u32) {
        let Some(part) = self.part() else {
            self.then_learn = true;
            self.choose_somebody();
            return;
        };
        let Some(open) = &self.open else {
            return;
        };
        let script = &open.script;
        let here = script.scene_at(script.piece_at(at));
        let speaks = |scene: &usize| script.speeches_in(&script.scenes[*scene], part) > 0;
        let scene = (here..script.scenes.len())
            .find(speaks)
            .or_else(|| (0..here).rev().find(speaks));
        let Some(scene) = scene else {
            return;
        };
        let range = script.scenes[scene].first..script.scenes[scene].last;
        let steps = learn::steps(script, part, range);
        let index = steps
            .iter()
            .position(|step| step.end > at)
            .unwrap_or_default();
        self.session = Some(Session {
            scene: Some(scene),
            steps,
            index,
            ..Session::default()
        });
        self.route = Route::Learn;
        self.keep_step(context);
    }

    /// Shows the title page of the open play, to take a part from.
    fn choose_somebody(&mut self) {
        if let Some(open) = &self.open {
            self.subject.clone_from(&open.id);
            self.go(Route::Bill);
        }
    }

    /// Starts on the lines of one stretch of the play, at the one that holds
    /// `at`.
    fn learn_range(&mut self, context: &mut Context, range: (u32, u32), at: u32) {
        let (Some(part), Some(open)) = (self.part(), &self.open) else {
            return;
        };
        let script = &open.script;
        let last = script.piece_at(range.1.saturating_sub(1)) + 1;
        let pieces = script.piece_at(range.0)..last;
        let steps = learn::steps(script, part, pieces);
        if steps.is_empty() {
            return;
        }
        let index = steps
            .iter()
            .position(|step| step.end > at)
            .unwrap_or_default();
        self.session = Some(Session {
            range: Some(range),
            steps,
            index,
            ..Session::default()
        });
        self.route = Route::Learn;
        self.keep_step(context);
    }

    /// Goes over the lines that were marked, from anywhere in the play.
    fn learn_marked(&mut self, context: &mut Context) {
        let (Some(part), Some(open)) = (self.part(), &self.open) else {
            return;
        };
        let Some(place) = self.saved.place(&open.id) else {
            return;
        };
        self.session = Some(Session {
            steps: learn::marked(&open.script, part, &place.again),
            ..Session::default()
        });
        self.route = Route::Learn;
        self.keep_step(context);
    }

    fn step(&self) -> Option<Step> {
        let session = self.session.as_ref()?;
        session.steps.get(session.index).copied()
    }

    /// Saves which line is being learned, so closing the reader in the middle
    /// of a scene comes back to the same line.
    fn keep_step(&mut self, context: &mut Context) {
        let step = self.step();
        let range = self.session.as_ref().and_then(|session| session.range);
        let Some(id) = self.open.as_ref().map(|open| open.id.clone()) else {
            return;
        };
        let place = self.saved.place_mut(&id);
        place.learning = step.map(|step| step.start);
        place.range = range.filter(|_| step.is_some());
        if let Some(step) = step {
            place.at = step.start;
        }
        self.save(context);
    }

    /// Moves on from a line, marking it to go over again or not.
    fn answered(&mut self, context: &mut Context, again: bool) {
        let Some(step) = self.step() else {
            return;
        };
        if let Some(id) = self.open.as_ref().map(|open| open.id.clone()) {
            let marked = &mut self.saved.place_mut(&id).again;
            if again {
                marked.insert(step.start);
            } else {
                marked.remove(&step.start);
            }
        }
        self.next_step(context);
    }

    fn next_step(&mut self, context: &mut Context) {
        if let Some(session) = &mut self.session {
            session.turn_to(session.index + 1);
        }
        self.keep_step(context);
    }

    fn previous_step(&mut self, context: &mut Context) {
        if let Some(session) = &mut self.session {
            session.turn_to(session.index.saturating_sub(1));
        }
        self.keep_step(context);
    }

    /// Goes from learning back to the page the line is on.
    fn leave_learning(&mut self, context: &mut Context) {
        let session = self.session.take();
        if let Some(id) = self.open.as_ref().map(|open| open.id.clone()) {
            let place = self.saved.place_mut(&id);
            place.learning = None;
            place.range = None;
        }
        // One scene was learned from its own page, and that is where Back
        // leads.
        let is_piece = session.is_some_and(|session| session.range.is_some());
        if is_piece
            && self
                .trail
                .last()
                .is_some_and(|(route, _)| *route == Route::Piece)
        {
            self.close(context);
            return;
        }
        self.route = Route::Script;
        self.turn_to(context, None);
        self.save(context);
    }

    fn choose_part(&mut self, context: &mut Context, part: Option<u16>) {
        let Some(open) = &self.open else {
            return;
        };
        let name = part
            .and_then(|part| open.script.parts.get(usize::from(part)))
            .map_or_else(String::new, |part| part.name.clone());
        let id = open.id.clone();
        let place = self.saved.place_mut(&id);
        if place.part != name {
            // The lines to go over were somebody else's.
            place.again.clear();
        }
        place.part = name;
        if part.is_none() {
            place.view = View::Whole;
        }
        let at = place.at;
        self.route = Route::Script;
        self.turn_to(context, None);
        if std::mem::take(&mut self.then_learn) && part.is_some() {
            self.learn_from(context, at);
        }
        self.save(context);
    }

    fn remove_open(&mut self, context: &mut Context) {
        let Some(open) = self.open.take() else {
            return;
        };
        if let Some(play) = library::find(&open.id) {
            context.shelf().remove(play.shelf_name());
        } else {
            context.shelf().remove(&open.id);
            // The receipt the import kept beside it.
            context.store().forget(&open.id);
        }
        self.saved.forget(&open.id);
        // The pages on the way here may be about the play that is gone.
        self.trail.clear();
        self.piece = None;
        self.route = Route::Library;
        self.list_page = 0;
        self.save(context);
    }

    /// Closes the play and goes back to where it was opened from.
    fn close(&mut self, context: &mut Context) {
        self.return_to_last();
        // The scenes and the title page of a script the owner sent are read
        // out of the script itself.
        let needs = matches!(
            self.route,
            Route::Bill | Route::Piece | Route::Duets | Route::Speeches
        );
        let is_own = self.open.as_ref().is_some_and(|open| self.is_own(&open.id));
        if !(needs && is_own) {
            self.open = None;
        }
        self.saved.open = None;
        self.save(context);
    }

    fn resize(&mut self, context: &mut Context, scale: Option<TextScale>) {
        if let Some(scale) = scale {
            self.saved.scale = scale;
            self.turn_to(context, None);
            self.save(context);
        }
    }

    fn back(&mut self, context: &mut Context) {
        if std::mem::take(&mut self.asking) || std::mem::take(&mut self.menu) {
            return;
        }
        self.notice = None;
        match self.route {
            Route::Library => {}
            Route::Learn => self.leave_learning(context),
            Route::Scenes => {
                self.return_to_last();
                self.turn_to(context, None);
            }
            Route::Script => self.close(context),
            Route::Opening => {
                if let Some(mut fetch) = self.coming.take() {
                    fetch.cancel(context);
                }
                self.fetching = None;
                self.saved.open = None;
                self.return_to_last();
                self.save(context);
            }
            _ => {
                self.then_learn = false;
                self.return_to_last();
                match self.route {
                    Route::Script => self.turn_to(context, None),
                    Route::Library | Route::Mine => self.open = None,
                    _ => {}
                }
            }
        }
    }

    /// Answers a tap on a page of the script or on its menu.
    fn act_on_script(&mut self, context: &mut Context, action: ActionId) {
        let had_menu = std::mem::take(&mut self.menu);
        if action == action_id("next") {
            if self.next_page(context) {
                self.save(context);
            }
        } else if action == action_id("previous") {
            if self.previous_page(context) {
                self.save(context);
            }
        } else if action == action_id("menu") {
            self.menu = !had_menu;
        } else if action == action_id("whole") || action == action_id("mine") {
            let view = if action == action_id("mine") {
                View::Mine
            } else {
                View::Whole
            };
            if let Some(id) = self.open.as_ref().map(|open| open.id.clone()) {
                self.saved.place_mut(&id).view = view;
            }
            self.turn_to(context, None);
            self.save(context);
        } else if action == action_id("smaller") {
            self.menu = true;
            self.resize(context, self.scale().smaller());
        } else if action == action_id("larger") {
            self.menu = true;
            self.resize(context, self.scale().larger());
        } else if action == action_id("parts") {
            self.choose_somebody();
        } else if action == action_id("scenes") {
            self.go(Route::Scenes);
            // The page that holds the scene being read.
            self.list_page = bills::PAGE_OF_HERE;
        } else if action == action_id("learn") {
            self.learn_from(context, self.at());
        } else if action == action_id("remove") {
            self.asking = true;
        } else if action == action_id("keep") {
            self.asking = false;
        } else if action == action_id("remove-now") {
            self.asking = false;
            self.remove_open(context);
        }
    }

    fn act_on_learning(&mut self, context: &mut Context, action: ActionId) {
        let word = self.step().and_then(|_| {
            (0..MOST_WORDS).find(|number| action == action_id(&format!("word-{number}")))
        });
        if let (Some(word), Some(session)) = (word, &mut self.session) {
            session.uncovered.insert(word);
        } else if action == action_id("show") {
            if let Some(session) = &mut self.session {
                session.shown = Shown::All;
            }
        } else if action == action_id("letters") {
            if let Some(session) = &mut self.session {
                session.shown = Shown::Letters;
            }
        } else if action == action_id("knew") {
            self.answered(context, false);
        } else if action == action_id("again") {
            self.answered(context, true);
        } else if action == action_id("marked") {
            self.learn_marked(context);
        } else if action == action_id("scene-again") {
            let first = self.session.as_ref().and_then(|session| {
                let step = session.steps.first()?;
                Some((session.range, step.start))
            });
            match first {
                Some((Some(range), at)) => self.learn_range(context, range, at),
                Some((None, at)) => self.learn_from(context, at),
                None => {}
            }
        } else if action == action_id("scene-next") {
            if let Some(at) = self.next_scene_start() {
                self.learn_from(context, at);
            }
        }
    }

    /// Where the next scene this part speaks in starts.
    fn next_scene_start(&self) -> Option<u32> {
        let part = self.part()?;
        let script = &self.open.as_ref()?.script;
        let scene = self.session.as_ref()?.scene?;
        script
            .scenes
            .iter()
            .skip(scene + 1)
            .find(|scene| script.speeches_in(scene, part) > 0)
            .map(|scene| script.pieces[scene.first].start)
    }

    fn act_on_list(&mut self, context: &mut Context, action: ActionId) {
        if action == action_id("list-next") {
            self.list_page += 1;
            return;
        }
        if action == action_id("list-previous") {
            self.list_page = self.list_page.saturating_sub(1);
            return;
        }
        if self.act_on_theatre(context, action) {
            return;
        }
        match self.route {
            Route::Opening if action == action_id("retry") => {
                if let Some(fetch) = &mut self.coming {
                    fetch.start(context);
                }
            }
            Route::Scenes => {
                let Some(open) = &self.open else {
                    return;
                };
                let chosen = (0..open.script.scenes.len())
                    .find(|scene| action == action_id(&format!("scene-{scene}")));
                if let Some(scene) = chosen {
                    let at = open.script.pieces[open.script.scenes[scene].first].start;
                    self.return_to_last();
                    self.turn_to(context, Some(at));
                    self.save(context);
                }
            }
            _ => {}
        }
    }

    /// Takes in a play that has just been put on the shelf.
    fn settle(&mut self, context: &mut Context, outcome: Outcome) {
        match outcome {
            Outcome::Elsewhere | Outcome::Nothing => {}
            Outcome::Added(own) => {
                self.saved.shelf.retain(|known| known.id != own.id);
                self.notice = Some((BannerLevel::Success, format!("Added {}.", own.title)));
                self.saved.shelf.insert(0, own);
                self.save(context);
                self.show(context);
            }
            Outcome::Refused => {
                if let Some(reason) = self.desk.refused.take() {
                    self.notice = Some((BannerLevel::Attention, reason));
                }
                self.show(context);
            }
        }
    }

    fn show(&mut self, context: &mut Context) {
        let screen = self.screen(context);
        context.set_screen(screen);
    }
}

impl KoboApp for Plays {
    fn on_start(&mut self, context: &mut Context) {
        context.store().load(saved::KEY);
        self.show(context);
    }

    fn on_foreground(&mut self, context: &mut Context) {
        if self.memory != Memory::Awaited {
            self.desk.look(context);
        }
        self.show(context);
    }

    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if action == ActionId::BACK {
            self.back(context);
        } else {
            match self.route {
                Route::Script => self.act_on_script(context, action),
                Route::Learn => self.act_on_learning(context, action),
                _ => self.act_on_list(context, action),
            }
        }
        self.show(context);
    }

    fn on_page_turn(&mut self, context: &mut Context, forward: bool) {
        match self.route {
            Route::Script if !self.menu && !self.asking => {
                let turned = if forward {
                    self.next_page(context)
                } else {
                    self.previous_page(context)
                };
                if !turned {
                    return;
                }
                self.save(context);
            }
            Route::Learn => {
                // The buttons of a reader that has them do the two things a
                // hand on the case can do without looking: show the line, and
                // go on. Neither changes what is marked.
                let covered = self.session.as_ref().is_some_and(Session::is_covered);
                if self.step().is_none() {
                    return;
                }
                if !forward {
                    self.previous_step(context);
                } else if covered {
                    self.act_on_learning(context, action_id("show"));
                } else {
                    self.next_step(context);
                }
            }
            Route::Script | Route::Library | Route::Add | Route::Opening | Route::Piece => return,
            _ => {
                let name = if forward {
                    "list-next"
                } else {
                    "list-previous"
                };
                self.act_on_list(context, action_id(name));
            }
        }
        self.show(context);
    }

    fn on_task(&mut self, context: &mut Context, task: TaskId, outcome: TaskOutcome) {
        let Some(fetch) = &mut self.coming else {
            return;
        };
        match fetch.advance(context, task, &outcome) {
            Progress::Elsewhere => return,
            Progress::Moving => {}
            Progress::Done(text) => {
                let play = fetch.play;
                self.coming = None;
                let mut upload = ShelfUpload::new(play.shelf_name(), text.clone().into_bytes());
                upload.start(context);
                self.keeping = Some((play.id.to_owned(), upload));
                self.opened(context, play.id, Script::parse(text));
            }
        }
        self.show(context);
    }

    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key != saved::KEY || self.memory != Memory::Awaited {
            return;
        }
        if let StoreResult::Loaded { value, .. } = result {
            self.memory = Memory::Kept;
            self.saved = value.map(|bytes| Saved::decode(&bytes)).unwrap_or_default();
        } else {
            self.memory = Memory::Unreadable;
            self.notice = Some((
                BannerLevel::Attention,
                "The places you had reached could not be read, and new ones are not being \
                     saved. Close Plays and open it again."
                    .to_owned(),
            ));
        }
        self.asked.company = self.saved.company;
        if let Some(id) = self.saved.open.clone() {
            self.choose(context, &id, Wish::Resume);
        }
        self.desk.look(context);
        self.show(context);
    }

    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        if key == saved::KEY {
            if matches!(result, StoreResult::Saved { .. }) {
                self.desk.tidy(context);
            } else if self.notice.is_none() {
                self.notice = Some((
                    BannerLevel::Attention,
                    "Your place could not be saved. The reader may be out of room.".to_owned(),
                ));
            }
            return;
        }
        let outcome = self.desk.on_save(context, key, &result);
        self.settle(context, outcome);
    }

    fn on_shelf(&mut self, context: &mut Context, name: &str, result: StoreResult) {
        if let Some((id, upload)) = &mut self.keeping {
            if upload.name() == name {
                match upload.advance(context, &result) {
                    ShelfProgress::Done => {
                        let id = std::mem::take(id);
                        self.keeping = None;
                        self.saved.keep(&id);
                        self.save(context);
                    }
                    ShelfProgress::Failed(_) => {
                        // It can be read now all the same, and is fetched
                        // again next time.
                        self.keeping = None;
                    }
                    ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {}
                }
                return;
            }
        }
        if let Some((id, download)) = &mut self.fetching {
            let kept = library::find(id).map(library::Play::shelf_name);
            if kept.as_deref().unwrap_or(id) == name {
                match download.advance(context, &result) {
                    ShelfProgress::Done => {
                        if let Some((id, download)) = self.fetching.take() {
                            let script = String::from_utf8(download.take())
                                .map_err(|_| "The copy on the reader is damaged.".to_owned())
                                .and_then(Script::parse);
                            self.opened(context, &id, script);
                            self.show(context);
                        }
                    }
                    ShelfProgress::Failed(_) => {
                        let id = id.clone();
                        self.fetching = None;
                        if library::find(&id).is_some() {
                            // The copy here is no good, and there is another.
                            self.saved.kept.retain(|kept| *kept != id);
                            self.bring(context, &id);
                            self.show(context);
                            return;
                        }
                        self.opened(
                            context,
                            &id,
                            Err("Its file could not be read. Send it again.".to_owned()),
                        );
                        self.show(context);
                    }
                    ShelfProgress::Moving { .. } | ShelfProgress::Elsewhere => {}
                }
                return;
            }
        }
        let outcome = self
            .desk
            .on_shelf(context, name, &result, &self.saved.shelf);
        self.settle(context, outcome);
    }
}

/// The number of a part in the open play, by its name.
fn open_part(open: Option<&Open>, name: &str) -> Option<u16> {
    open.and_then(|open| open.script.part_named(name))
}

fn main() -> ExitCode {
    match kobo_sdk::run("plays", Plays::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("kobo-plays: {error}");
            ExitCode::FAILURE
        }
    }
}
