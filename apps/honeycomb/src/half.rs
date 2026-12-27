//! One way to play, with its own puzzles, its own record and the page as it
//! was left. The app has two of these and shows one, so going from one way to
//! the other and back finds everything where it was.
use super::art::Plan;
use super::game::{Game, Progress, Puzzle, Way};
use super::recover::SetAside;
use super::saved;
use super::view::{Page, START};
use kobo_sdk::game::Menu;
use kobo_sdk::{Context, DisplayMetrics, StoreResult};
use kobo_state::draft::{Draft, Status};

/// What the page's [`Plan`] was measured for. Any of these changing
/// means measuring again; a word found or a letter tapped does not.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Measured {
    metrics: DisplayMetrics,
    puzzle: usize,
    unsaved: bool,
}

pub struct Half {
    pub puzzles: Vec<Puzzle>,
    pub game: Game,
    pub notice: String,
    /// The word that has just gone in, which stands out until the next one.
    pub newest: Option<usize>,
    plan: Option<(Measured, Plan)>,
    pub draft: Draft,
    active: Option<u64>,
    pub loaded: bool,
    pub load_error: Option<String>,
    pub set_aside: SetAside,
}

impl Half {
    pub fn new(way: Way) -> Self {
        let puzzles = way.pack();
        Self {
            game: Game::new(&puzzles),
            puzzles,
            notice: START.to_owned(),
            newest: None,
            plan: None,
            draft: Draft::restored(Vec::new(), saved::LIMIT).expect("bounded empty draft"),
            active: None,
            loaded: false,
            load_error: None,
            set_aside: SetAside::default(),
        }
    }

    pub fn key(&self) -> &'static str {
        saved::key(self.game.way)
    }

    pub fn puzzle(&self) -> &Puzzle {
        &self.puzzles[self.game.puzzle]
    }

    pub fn finished(&self) -> bool {
        self.game.finished(&self.puzzles)
    }

    pub fn save(&mut self, context: &mut Context) {
        let bytes =
            saved::encode(&self.game, &self.puzzles).expect("a finished pack fits the record");
        self.draft.replace(bytes).expect("bounded game draft");
        self.pump(context);
    }

    fn pump(&mut self, context: &mut Context) {
        if let Some(write) = self.draft.begin() {
            self.active = Some(write.revision);
            context.store().save(self.key(), write.bytes);
        }
    }

    pub fn retry_save(&mut self, context: &mut Context) {
        self.draft.retry();
        self.pump(context);
    }

    pub fn unsaved(&self) -> bool {
        matches!(self.draft.status(), Status::Failed(_))
    }

    /// Whether nothing would be lost if the app were stopped now.
    pub fn kept(&self) -> bool {
        !self.loaded || matches!(self.draft.status(), Status::Saved)
    }

    pub fn page(&self, metrics: DisplayMetrics, menu: Menu) -> Page<'_> {
        Page {
            puzzles: &self.puzzles,
            game: &self.game,
            notice: &self.notice,
            newest: self.newest,
            unsaved: self.unsaved(),
            menu,
            metrics,
        }
    }

    /// How the page is shared out, measured only when it could have changed:
    /// measuring lays the page out several times over.
    pub fn plan(&mut self, metrics: DisplayMetrics) -> Plan {
        let wanted = Measured {
            metrics,
            puzzle: self.game.puzzle,
            unsaved: self.unsaved(),
        };
        if let Some((measured, plan)) = &self.plan {
            if *measured == wanted {
                return plan.clone();
            }
        }
        let plan = self.page(metrics, Menu::default()).plan();
        self.plan = Some((wanted, plan.clone()));
        plan
    }

    pub fn open(&mut self, puzzle: usize) {
        self.game.open(puzzle, &self.puzzles);
        self.quiet();
    }

    /// Says how to begin to somebody who has not begun this way, and nothing
    /// to anybody else.
    pub fn quiet(&mut self) {
        self.newest = None;
        self.notice.clear();
        if !self.game.progress.iter().any(Progress::started) {
            self.notice.push_str(START);
        }
    }

    /// Takes the record that was asked for when the app opened.
    pub fn on_load(&mut self, result: StoreResult) {
        match result {
            StoreResult::Loaded {
                value: Some(bytes), ..
            } => match saved::decode(&bytes, &self.puzzles) {
                Ok(game) => {
                    self.game = game;
                    self.quiet();
                    self.draft = Draft::restored(bytes, saved::LIMIT).expect("a record in bounds");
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
    }

    /// The answer to a write, whichever record it was for. Returns whether the
    /// page has changed.
    pub fn on_save(&mut self, context: &mut Context, key: &str, result: &StoreResult) -> bool {
        if let Some(kept) = self.set_aside.on_save(key, result) {
            // With the unreadable record copied, the fresh one is written at
            // once, so reopening finds it rather than the same failure.
            if kept {
                self.loaded = true;
                self.load_error = None;
                self.save(context);
            }
            return true;
        }
        if key != self.key() {
            return false;
        }
        let Some(revision) = self.active.take() else {
            return false;
        };
        let before = self.unsaved();
        self.draft.finish(
            revision,
            if matches!(result, StoreResult::Saved { .. }) {
                Ok(())
            } else {
                Err("Storage could not be written.".into())
            },
        );
        self.pump(context);
        // An answered save changes nothing on the page unless it failed or a
        // failure is over, so the panel is left alone.
        before != self.unsaved()
    }
}
