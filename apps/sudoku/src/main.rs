//! Sudoku, and Killer Sudoku beside it. Each kind keeps its own game, and the
//! app opens on whichever was played last.
mod classic;
mod grid;
mod keep;
mod killer;
mod pages;
mod record;
mod recover;
#[cfg(test)]
mod tests;
use classic::Classic;
use keep::Half;
use killer::Killer;
use kobo_sdk::{action_id, ActionId, Context, KoboApp, Orientation, Screen, StoreResult};
use std::process::ExitCode;

/// Where the kind played last is kept. It has a record of its own because the
/// classic game's record is read by released versions, which refuse one they
/// do not know every line of.
const KIND_KEY: &str = "kind";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Kind {
    #[default]
    Classic,
    Killer,
}

#[derive(Default)]
struct App {
    kind: Kind,
    classic: Classic,
    /// Made when it is first opened, so that somebody who only plays the
    /// classic kind never waits for the other one's puzzles.
    killer: Option<Box<Killer>>,
    sent_orientation: Option<Orientation>,
}

impl App {
    fn half(&mut self) -> &mut dyn Half {
        match (self.kind, &mut self.killer) {
            (Kind::Killer, Some(killer)) => &mut **killer,
            _ => &mut self.classic,
        }
    }

    fn screen(&self, context: &Context) -> Screen {
        match (self.kind, &self.killer) {
            (Kind::Killer, Some(killer)) => killer.screen(context),
            _ => self.classic.screen(context),
        }
    }

    fn show(&mut self, context: &mut Context) {
        let orientation = match self.kind {
            Kind::Classic => self.classic.orientation(),
            Kind::Killer => Orientation::Portrait,
        };
        if self.sent_orientation != Some(orientation) {
            context.set_orientation(orientation);
            self.sent_orientation = Some(orientation);
        }
        if let (Kind::Killer, Some(killer)) = (self.kind, &mut self.killer) {
            killer.put_pictures(context);
        }
        context.set_screen(self.screen(context));
    }

    /// Makes `kind` the one on the page, reading its game if this is the first
    /// time it is wanted.
    fn turn_to(&mut self, context: &mut Context, kind: Kind) {
        self.kind = kind;
        if kind == Kind::Killer && self.killer.is_none() {
            let killer = Box::<Killer>::default();
            killer.keep().load(context);
            self.killer = Some(killer);
        }
    }

    /// Whether a tap was the word that opens the other kind. The two have
    /// names of their own, so a finger that lands twice on a slow screen does
    /// not go there and back.
    fn chosen(&mut self, action: ActionId) -> Option<Kind> {
        let kind = match self.kind {
            Kind::Classic if action == action_id(pages::KILLER.0) => Kind::Killer,
            Kind::Killer if action == action_id(pages::CLASSIC.0) => Kind::Classic,
            _ => return None,
        };
        (!self.half().keep().busy()).then_some(kind)
    }
}

impl KoboApp for App {
    fn on_start(&mut self, context: &mut Context) {
        // The classic game is asked for at the same time rather than after the
        // answer, so finding out which kind to open costs it nothing.
        context.store().load(KIND_KEY);
        self.classic.keep().load(context);
        self.show(context);
    }
    fn on_load(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        let answered = match key {
            KIND_KEY => {
                // Anything but the one word means the classic kind, which is
                // what a reader who has only had earlier versions was playing.
                if matches!(&result, StoreResult::Loaded { value: Some(kind), .. } if kind == b"killer")
                {
                    self.turn_to(context, Kind::Killer);
                }
                return;
            }
            classic::saved::KEY => {
                self.classic.on_load(context, result);
                Kind::Classic
            }
            killer::saved::KEY => {
                if let Some(killer) = &mut self.killer {
                    killer.on_load(context, result);
                }
                Kind::Killer
            }
            _ => return,
        };
        if answered == self.kind {
            self.show(context);
        }
    }
    fn on_store(&mut self, context: &mut Context, result: StoreResult) {
        // Only the kind on the page can have asked, because the way to the
        // other one is not offered while a copy is being made.
        if self.half().on_keys(context, result) {
            self.show(context);
        }
    }
    fn on_save(&mut self, context: &mut Context, key: &str, result: StoreResult) {
        // The kind is not worth a word when it could not be written: the app
        // opens on the other one, a tap away from this.
        let classic = self.classic.on_save(context, key, &result);
        let killer = match &mut self.killer {
            Some(killer) => killer.on_save(context, key, &result),
            None => false,
        };
        if match self.kind {
            Kind::Classic => classic,
            Kind::Killer => killer,
        } {
            self.show(context);
        }
    }
    fn on_background(&mut self, context: &mut Context) {
        self.classic.keep_mut().pump(context);
        if let Some(killer) = &mut self.killer {
            killer.keep_mut().pump(context);
        }
    }
    /// The runtime may have let the pictures go while another app was in
    /// front, so they are handed over again.
    fn on_foreground(&mut self, context: &mut Context) {
        if let Some(killer) = &mut self.killer {
            killer.forget_pictures();
            if self.kind == Kind::Killer {
                self.show(context);
            }
        }
    }
    fn on_page_turn(&mut self, context: &mut Context, forward: bool) {
        if let (Kind::Killer, Some(killer)) = (self.kind, &mut self.killer) {
            if killer.turn(context, forward) {
                self.show(context);
            }
        }
    }
    fn can_suspend(&self) -> bool {
        self.classic.keep().can_suspend()
            && self
                .killer
                .as_ref()
                .is_none_or(|killer| killer.keep().can_suspend())
    }
    fn on_action(&mut self, context: &mut Context, action: ActionId) {
        if let Some(kind) = self.chosen(action) {
            self.half().leave();
            self.turn_to(context, kind);
            let word: &[u8] = match kind {
                Kind::Classic => b"classic",
                Kind::Killer => b"killer",
            };
            context.store().save(KIND_KEY, word.to_vec());
            // A game still on its way from the shelf is drawn when it comes,
            // rather than after a page that only says it is coming.
            if self.half().keep().settled() {
                self.show(context);
            }
        } else if self.half().on_action(context, action) {
            self.show(context);
        }
    }
}

fn main() -> ExitCode {
    match kobo_sdk::run("sudoku", App::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("sudoku: {error}");
            ExitCode::FAILURE
        }
    }
}
