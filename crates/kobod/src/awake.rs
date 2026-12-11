//! Holding sleep off for an application, on the owner's say-so.
//!
//! A reader that sleeps on its own after a quiet spell is right for reading
//! and wrong for a few things that are in use with nobody touching them: a
//! photo frame on a shelf, a score on a music stand, a reader other devices
//! send their traffic through. Those applications ask to keep the reader
//! awake. The first time one asks, the runtime asks the owner, because
//! sleep is what keeps the battery alive and an application should not be
//! able to spend it unseen.
//!
//! An answer of yes holds until the application lets the reader sleep
//! again, leaves, or stops renewing. The application's next ask after
//! letting go is a new question, so a switch turned off and on again asks
//! again, and an application that renews a hold it already has, as a frame
//! does with every photo, is not asked twice.
//!
//! An answer of no holds until the application closes. Applications renew
//! on a timer, Birds with every look at its shelf, and a no that was
//! forgotten put the question straight back up a few seconds after Cancel,
//! over and over, with nothing else on the panel reachable in between.
//! Opening the application again asks again.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

/// The longest one ask holds sleep off. An application that is still in use
/// asks again before then; one that stopped answering lets the reader sleep
/// within the hour rather than never.
pub const MAX_HOLD: Duration = Duration::from_secs(60 * 60);

/// What to do with an application's ask.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Ask {
    /// The owner already said yes to this application: held, for this long.
    Granted(Duration),
    /// The owner has to be asked first.
    Confirm,
    /// The owner already said no to this application while it is open.
    Refused,
}

/// The holds the owner agreed to, by application name, each with the time
/// it runs out.
#[derive(Debug, Default)]
pub struct Holds {
    until: BTreeMap<String, Instant>,
    refused: BTreeSet<String>,
}

impl Holds {
    /// An application asks to keep the reader awake for `seconds`.
    #[must_use]
    pub fn ask(&mut self, app: &str, seconds: u32, now: Instant) -> Ask {
        if self.refused.contains(app) {
            Ask::Refused
        } else if self.until.contains_key(app) {
            Ask::Granted(self.hold(app, seconds, now))
        } else {
            Ask::Confirm
        }
    }

    /// The owner said yes. Returns how long the hold lasts.
    pub fn confirm(&mut self, app: &str, seconds: u32, now: Instant) -> Duration {
        self.hold(app, seconds, now)
    }

    /// The owner said no. The application is not asked about again until
    /// it closes.
    pub fn refuse(&mut self, app: &str) {
        self.until.remove(app);
        self.refused.insert(app.to_owned());
    }

    /// The application let go. Its next ask is a new question, unless the
    /// owner said no to it while it has been open.
    pub fn release(&mut self, app: &str) {
        self.until.remove(app);
    }

    /// The application closed. Whatever the owner answered, the next time it
    /// is opened and asks is a new question.
    pub fn forget(&mut self, app: &str) {
        self.until.remove(app);
        self.refused.remove(app);
    }

    /// Whether `app` holds sleep off at `now`. Asked only of the
    /// application in front: a hold is for something on the panel being
    /// used, and one left behind in the background would keep the reader
    /// awake under a book. A hold that ran out is no hold, though the
    /// application keeps the owner's yes until it lets go, so asking again
    /// late still needs no second question.
    #[must_use]
    pub fn holds(&self, app: &str, now: Instant) -> bool {
        self.until.get(app).is_some_and(|until| *until > now)
    }

    fn hold(&mut self, app: &str, seconds: u32, now: Instant) -> Duration {
        let held = Duration::from_secs(u64::from(seconds)).min(MAX_HOLD);
        self.until.insert(app.to_owned(), now + held);
        held
    }
}

/// The question's title.
pub const TITLE: &str = "Turn off auto-sleep?";

/// The question, naming the application that asks.
#[must_use]
pub fn question(app: &str) -> String {
    format!(
        "Auto-sleep will be off while {app} is in use. The power button still puts the reader to sleep."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_ask_needs_the_owner_and_a_renewal_after_yes_does_not() {
        let mut holds = Holds::default();
        let now = Instant::now();
        assert_eq!(holds.ask("frame", 960, now), Ask::Confirm);
        assert!(!holds.holds("frame", now));
        assert_eq!(holds.confirm("frame", 960, now), Duration::from_secs(960));
        assert!(holds.holds("frame", now));
        let later = now + Duration::from_secs(900);
        assert_eq!(
            holds.ask("frame", 960, later),
            Ask::Granted(Duration::from_secs(960))
        );
        assert!(holds.holds("frame", later + Duration::from_secs(900)));
    }

    #[test]
    fn letting_go_ends_the_hold_and_the_next_ask_is_a_new_question() {
        let mut holds = Holds::default();
        let now = Instant::now();
        let _ = holds.confirm("tailscale", 3600, now);
        holds.release("tailscale");
        assert!(!holds.holds("tailscale", now));
        assert_eq!(holds.ask("tailscale", 3600, now), Ask::Confirm);
    }

    #[test]
    fn a_hold_runs_out_after_an_hour_at_most_unless_it_is_renewed() {
        let mut holds = Holds::default();
        let now = Instant::now();
        assert_eq!(holds.confirm("musicstand", 4 * 3600, now), MAX_HOLD);
        assert!(!holds.holds("musicstand", now + MAX_HOLD));
        // The yes still stands, so a late renewal is not asked again.
        assert!(matches!(
            holds.ask("musicstand", 60, now + MAX_HOLD),
            Ask::Granted(_)
        ));
    }

    #[test]
    fn a_no_stands_while_the_application_is_open_and_closing_it_asks_again() {
        let mut holds = Holds::default();
        let now = Instant::now();
        assert_eq!(holds.ask("birds", 60, now), Ask::Confirm);
        holds.refuse("birds");
        assert_eq!(holds.ask("birds", 60, now), Ask::Refused);
        // Letting go and asking again, as Birds does when it comes back to
        // the front, is still the same open application.
        holds.release("birds");
        assert_eq!(holds.ask("birds", 60, now), Ask::Refused);
        assert!(!holds.holds("birds", now));
        holds.forget("birds");
        assert_eq!(holds.ask("birds", 60, now), Ask::Confirm);
    }

    #[test]
    fn a_no_to_one_application_leaves_another_asking() {
        let mut holds = Holds::default();
        let now = Instant::now();
        holds.refuse("birds");
        assert_eq!(holds.ask("frame", 600, now), Ask::Confirm);
    }

    #[test]
    fn one_application_letting_go_leaves_another_holding() {
        let mut holds = Holds::default();
        let now = Instant::now();
        let _ = holds.confirm("frame", 600, now);
        let _ = holds.confirm("birds", 60, now);
        holds.release("birds");
        assert!(holds.holds("frame", now));
        assert!(!holds.holds("birds", now));
    }

    #[test]
    fn the_question_names_the_application_and_the_way_to_sleep_anyway() {
        let asked = question("Frame");
        assert!(asked.starts_with("Auto-sleep will be off while Frame is in use."));
        assert!(asked.contains("power button"));
    }
}
