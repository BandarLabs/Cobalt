//! Keeping one kind of puzzle on the shelf: opening it, saving each change,
//! and the way past a record that cannot be read.
//!
//! Each kind has a record of its own, so one that cannot be read or written
//! never stands in the way of the other.
use crate::recover::{SetAside, Wording};
use kobo_sdk::{action_id, ActionId, Context, Screen, ScreenBuilder, StoreResult};
use kobo_state::draft::{Draft, Status};
use kobo_state::record::Error;

pub struct Keep {
    key: &'static str,
    limit: usize,
    pub draft: Draft,
    active: Option<u64>,
    pub loaded: bool,
    pub load_error: Option<String>,
    set_aside: SetAside,
}

impl Keep {
    pub fn new(key: &'static str, limit: usize) -> Self {
        Self {
            key,
            limit,
            draft: Draft::restored(Vec::new(), limit).expect("bounded empty draft"),
            active: None,
            loaded: false,
            load_error: None,
            set_aside: SetAside::default(),
        }
    }
    pub fn load(&self, context: &mut Context) {
        context.store().load(self.key);
    }
    /// Whether there is anything to show: the game, or why it did not open.
    pub const fn settled(&self) -> bool {
        self.loaded || self.load_error.is_some()
    }
    /// Whether a copy of an unreadable record is being made.
    pub fn busy(&self) -> bool {
        self.set_aside.busy()
    }
    pub fn pump(&mut self, context: &mut Context) {
        if let Some(write) = self.draft.begin() {
            self.active = Some(write.revision);
            context.store().save(self.key, write.bytes);
        }
    }
    pub fn retry(&mut self, context: &mut Context) {
        self.draft.retry();
        self.pump(context);
    }
    pub fn failed(&self) -> bool {
        matches!(self.draft.status(), Status::Failed(_))
    }
    pub fn can_suspend(&self) -> bool {
        !self.loaded || matches!(self.draft.status(), Status::Saved)
    }
    /// The screen in place of the board until there is a board to show.
    pub fn screen(&self, context: &Context, wording: &Wording<'_>, other: (&str, &str)) -> Screen {
        let head = || ScreenBuilder::new("sudoku").top_bar("Sudoku");
        match &self.load_error {
            // A splash with the fix directly under its reason, the shape every
            // other whole-screen failure takes.
            Some(error) => self
                .set_aside
                .screen(head, &context.metrics(), error, wording, other),
            None => head().text("Opening your game…").build(),
        }
    }
}

/// One kind of puzzle: its screens, and the record it keeps.
pub trait Half {
    fn keep(&self) -> &Keep;
    fn keep_mut(&mut self) -> &mut Keep;
    /// The game as it is written down.
    fn record(&self) -> Vec<u8>;
    /// Takes up a game that was written down.
    fn read(&mut self, bytes: &[u8]) -> Result<(), Error>;
    /// A tap on the board, or on a page that opened from it. The game is
    /// saved afterwards if it changed.
    fn play(&mut self, context: &mut Context, action: ActionId);
    /// The other kind has been chosen, so nothing said in passing is left
    /// over for when this one comes back.
    fn leave(&mut self);

    fn save(&mut self, context: &mut Context) {
        let bytes = self.record();
        let keep = self.keep_mut();
        keep.draft.replace(bytes).expect("bounded game draft");
        keep.pump(context);
    }
    fn on_load(&mut self, context: &mut Context, result: StoreResult) {
        if self.keep().loaded {
            return;
        }
        match result {
            StoreResult::Loaded {
                value: Some(bytes), ..
            } => match self.read(&bytes) {
                Ok(()) => {
                    let keep = self.keep_mut();
                    keep.draft = Draft::restored(bytes, keep.limit).expect("validated record");
                    keep.loaded = true;
                    keep.load_error = None;
                }
                Err(error) => {
                    self.keep_mut().load_error = Some(error.to_string());
                    self.keep_mut().set_aside.hold(bytes);
                }
            },
            StoreResult::Loaded { value: None, .. } => self.begin(context),
            _ => self.keep_mut().load_error = Some("Storage could not be read.".into()),
        }
    }
    /// Starts on a new game and writes it at once, so reopening finds it.
    fn begin(&mut self, context: &mut Context) {
        self.keep_mut().loaded = true;
        self.keep_mut().load_error = None;
        self.save(context);
    }
    /// The list of keys, for the copy of a record that could not be read.
    /// Returns whether this half had asked for it.
    fn on_keys(&mut self, context: &mut Context, result: StoreResult) -> bool {
        let keep = self.keep_mut();
        keep.set_aside.on_keys(context, keep.key, result)
    }
    /// The answer to a write. Returns whether the screen has to be drawn
    /// again: a save that went through changes nothing the player can see.
    fn on_save(&mut self, context: &mut Context, key: &str, result: &StoreResult) -> bool {
        if let Some(kept) = self.keep_mut().set_aside.on_save(key, result) {
            if kept {
                self.begin(context);
            }
            return true;
        }
        let keep = self.keep_mut();
        if key != keep.key {
            return false;
        }
        let Some(revision) = keep.active.take() else {
            return false;
        };
        let failed = keep.failed();
        keep.draft.finish(
            revision,
            if matches!(result, StoreResult::Saved { .. }) {
                Ok(())
            } else {
                Err("Storage could not be written.".into())
            },
        );
        keep.pump(context);
        failed != keep.failed()
    }
    /// A tap, wherever this half is. Returns whether to draw again.
    fn on_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if self.keep().loaded {
            self.play(context, action);
            return true;
        }
        let keep = self.keep_mut();
        if keep.set_aside.action(context, action) {
            return true;
        }
        if action == action_id("retry-load")
            && !keep.set_aside.busy()
            && keep.load_error.take().is_some()
        {
            keep.set_aside.clear();
            keep.load(context);
            return true;
        }
        false
    }
}
