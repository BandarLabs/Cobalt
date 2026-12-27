//! Keeping the reader awake while a page of a manual is on the screen.
//!
//! A page read beside a keyboard is in use for hours without a touch, and
//! auto-sleep takes any quiet spell for the end of reading. The runtime asks
//! the owner before the first hold counts, and ends every hold itself when the
//! battery is low. An article of a library is read and put down like a book,
//! and lets the reader sleep.

use super::{App, View};
use crate::pack::Kind;
use kobo_sdk::{Context, DenyReason, DeviceResult, Task, TaskId};
use std::time::Duration;

/// How long one request holds. It outlasts the next request by enough that a
/// late one leaves no gap, and runs out soon after the application stops.
const HOLD: Duration = Duration::from_secs(15 * 60);
/// How long between requests, which is the longest a task may wait.
const BETWEEN: u32 = 5 * 60;
/// How many requests follow a touch: ten hours of them, a working day. A page
/// forgotten on a desk does not run the battery down over a weekend.
const AFTER_A_TOUCH: u16 = 120;

#[derive(Debug, Default)]
pub(crate) struct Awake {
    /// Whether the reader is being held awake now, as far as is known here.
    held: bool,
    /// Whether the owner's yes has been asked for since it was last given up.
    asked: bool,
    tick: Option<TaskId>,
    left: u16,
    /// Why the last request was turned down.
    refused: Option<DenyReason>,
}

impl App {
    /// Whether what is on the screen is a page to keep there.
    fn stays(&self) -> bool {
        self.view == View::Article && self.kind() == Kind::Manual
    }

    /// Holds the reader awake for the page on the screen. Called whenever the
    /// owner opens or touches one.
    pub(super) fn stay_awake(&mut self, context: &mut Context) {
        if !self.here.awake || !self.stays() {
            return;
        }
        self.awake.left = AFTER_A_TOUCH;
        // The requests that are already coming cover this touch too.
        if !self.awake.held || self.awake.refused.is_some() || self.awake.tick.is_none() {
            self.hold(context);
        }
    }

    /// Starts anew after the reader slept, when the hold may have run out.
    pub(super) fn awake_again(&mut self, context: &mut Context) {
        self.stop_asking(context);
        self.stay_awake(context);
    }

    fn hold(&mut self, context: &mut Context) {
        context.device().keep_awake(HOLD);
        self.awake.held = true;
        self.awake.asked = true;
        if self.awake.tick.is_none() {
            self.awake.tick = context.spawn(Task::Sleep { seconds: BETWEEN });
        }
    }

    /// Asks again when it is time to. Returns whether the task was this one.
    pub(super) fn held_on(&mut self, context: &mut Context, task: TaskId) -> bool {
        if self.awake.tick != Some(task) {
            return false;
        }
        self.awake.tick = None;
        if self.awake.held && self.awake.left > 0 {
            self.awake.left -= 1;
            self.hold(context);
        } else {
            self.awake.held = false;
        }
        true
    }

    /// Lets the reader sleep as usual once no page is on the screen.
    ///
    /// The hold is cut to a second and not given up. Giving it up also gives
    /// up the owner's yes, and the question would come back with every page
    /// opened from the contents.
    pub(super) fn rest(&mut self, context: &mut Context) {
        if self.stays() || !self.awake.held {
            return;
        }
        if self.awake.refused.is_none() {
            context.device().keep_awake(Duration::from_secs(1));
        }
        self.stop_asking(context);
    }

    /// Gives the hold up altogether: the application is being left, or the
    /// owner has turned it off.
    pub(super) fn let_sleep(&mut self, context: &mut Context) {
        self.stop_asking(context);
        if std::mem::take(&mut self.awake.asked) {
            context.device().allow_sleep();
        }
    }

    fn stop_asking(&mut self, context: &mut Context) {
        self.awake.held = false;
        if let Some(tick) = self.awake.tick.take() {
            context.cancel(tick);
        }
    }

    /// The owner turned the setting over.
    pub(super) fn turn_awake_over(&mut self, context: &mut Context) {
        self.here.awake = !self.here.awake;
        if !self.here.awake {
            self.let_sleep(context);
        }
        self.save_here(context);
    }

    pub(super) fn answered_awake(&mut self, context: &mut Context, result: &DeviceResult) {
        let refused = match result {
            DeviceResult::Denied(reason) => Some(*reason),
            _ => None,
        };
        if refused != self.awake.refused {
            self.awake.refused = refused;
            if self.view == View::About {
                self.show(context);
            }
        }
    }

    /// What the setting costs, or why it is not doing what it says.
    pub(super) fn awake_words(&self) -> &'static str {
        if !self.here.awake {
            return "The reader sleeps at the time chosen in Settings.";
        }
        match self.awake.refused {
            None => "This uses more battery.",
            Some(DenyReason::WithheldForBattery) => {
                "The battery is low, so the reader may go to sleep. Charge it to keep a page on."
            }
            Some(DenyReason::PolicyRejected) => {
                "Auto-sleep stays on, as chosen when you were asked. Close this app and open it \
                 again to choose again."
            }
            Some(_) => "This reader cannot be kept awake, so it sleeps as usual.",
        }
    }
}
