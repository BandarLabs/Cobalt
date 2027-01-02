//! What goes on the panel between a tap on an application and its first
//! screen.
//!
//! Nearly every application asks the store for what it saved and draws before
//! the answer is in. What it draws then is drawn from nothing: "Connect
//! Mealie" to an owner who connected it months ago, "No stories yet" over a
//! full shelf. The answer lands a moment later and the page is drawn again,
//! which on E Ink is a wrong page the owner has time to read, and then a
//! flash.
//!
//! So the first screen of an application that asked for what it saved is kept
//! aside until the application has gone quiet, and only the last one it drew
//! by then reaches the panel. What was on the panel before stays there
//! meanwhile, which is the launcher saying what is starting.

use kobo_protocol::StoreRequest;
use kobo_ui::ActionId;
use std::time::{Duration, Instant};

/// How long an application says nothing before it is taken to have dealt with
/// the answers it was given.
///
/// The runtime answers the store at once, and an application draws again for
/// most answers, so its silence is the only sign that it is through them.
pub const QUIET: Duration = Duration::from_millis(120);

/// The longest a first screen is kept, however busy its application is. Past
/// this the owner is better served by what there is than by waiting.
pub const LONGEST: Duration = Duration::from_millis(700);

/// Where one application's first screen stands.
#[derive(Debug)]
pub enum Opening<S> {
    /// Nothing drawn yet, and whether it has asked for anything it saved.
    Waiting { asked: bool },
    /// Drawn, and kept aside.
    Kept {
        screen: S,
        since: Instant,
        heard: Instant,
    },
    /// Its first screen has gone to the panel. Every later one goes straight
    /// there.
    Shown,
}

impl<S> Default for Opening<S> {
    fn default() -> Self {
        Self::Waiting { asked: false }
    }
}

impl<S> Opening<S> {
    /// Home and Books already wait for their saved state before drawing.
    /// Waiting for another quiet period holds a complete page off the panel.
    #[must_use]
    pub fn for_app(name: &str) -> Self {
        match name {
            "launcher" | "books" => Self::at_once(),
            _ => Self::default(),
        }
    }

    /// An application whose first screen is never kept, because it waits for
    /// what it needs by itself.
    #[must_use]
    pub const fn at_once() -> Self {
        Self::Shown
    }

    /// The application said something, whatever it was.
    pub fn heard(&mut self, now: Instant) {
        if let Self::Kept { heard, .. } = self {
            *heard = now;
        }
    }

    /// The application asked for something it saved.
    pub fn asked(&mut self) {
        if let Self::Waiting { asked } = self {
            *asked = true;
        }
    }

    /// The application drew `screen`. Gives it back if it goes on the panel
    /// now, and keeps it, in place of any kept before, if it does not.
    pub fn drew(&mut self, screen: S, now: Instant) -> Option<S> {
        match self {
            Self::Shown => Some(screen),
            Self::Waiting { asked: false } => {
                *self = Self::Shown;
                Some(screen)
            }
            Self::Waiting { asked: true } => {
                *self = Self::Kept {
                    screen,
                    since: now,
                    heard: now,
                };
                None
            }
            Self::Kept {
                screen: kept,
                heard,
                ..
            } => {
                *kept = screen;
                *heard = now;
                None
            }
        }
    }

    /// How long until the screen kept here is due, if one is.
    #[must_use]
    pub fn wait(&self, now: Instant) -> Option<Duration> {
        let Self::Kept { since, heard, .. } = self else {
            return None;
        };
        let due = (*heard + QUIET).min(*since + LONGEST);
        Some(due.saturating_duration_since(now))
    }

    /// The screen kept here, once it is due.
    pub fn due(&mut self, now: Instant) -> Option<S> {
        if self.wait(now)? > Duration::ZERO {
            return None;
        }
        match std::mem::replace(self, Self::Shown) {
            Self::Kept { screen, .. } => Some(screen),
            Self::Waiting { .. } | Self::Shown => None,
        }
    }
}

/// Whether a tap on what is still on the panel, while the application opened
/// from it has drawn nothing, asks to go back.
///
/// Nothing else on that screen can be answered: the application that drew it
/// is no longer in front, and the one that is has not been seen. The launcher
/// names its button "back", and every other way out is the bar's.
#[must_use]
pub fn leaves(action: ActionId) -> bool {
    action == ActionId::BACK || action == ActionId::from_name("back")
}

/// Whether `request` asks for something saved, which a first screen is worth
/// waiting for. Saving and removing are not, however early they come.
#[must_use]
pub const fn reads_what_was_saved(request: &StoreRequest) -> bool {
    matches!(
        request,
        StoreRequest::Load { .. }
            | StoreRequest::List
            | StoreRequest::ShelfRead { .. }
            | StoreRequest::ShelfList
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: Duration = Duration::from_millis(10);

    fn asked() -> Opening<&'static str> {
        let mut opening = Opening::default();
        opening.asked();
        opening
    }

    #[test]
    fn an_application_that_saved_nothing_is_drawn_at_once() {
        let now = Instant::now();
        let mut opening = Opening::default();
        assert_eq!(opening.drew("clock", now), Some("clock"));
        assert_eq!(opening.wait(now), None);
        assert_eq!(opening.drew("later", now), Some("later"));
    }

    #[test]
    fn a_screen_drawn_before_the_answers_is_replaced_by_the_one_drawn_after() {
        let now = Instant::now();
        let mut opening = asked();
        assert_eq!(opening.drew("Connect Mealie", now), None);
        assert_eq!(opening.due(now + QUIET.saturating_sub(STEP)), None);
        assert_eq!(
            opening.drew("Tonight", now + QUIET.saturating_sub(STEP)),
            None
        );
        let almost = now + QUIET.saturating_sub(STEP) + QUIET.saturating_sub(STEP);
        let settled = almost + STEP;
        assert_eq!(opening.due(almost), None);
        assert_eq!(opening.due(settled), Some("Tonight"));
        assert_eq!(opening.due(settled), None, "drawn once");
        assert_eq!(opening.drew("Recipe", settled), Some("Recipe"));
    }

    #[test]
    fn a_new_owner_sees_the_first_screen_once_the_application_is_quiet() {
        let now = Instant::now();
        let mut opening = asked();
        assert_eq!(opening.drew("Connect Mealie", now), None);
        assert_eq!(opening.wait(now), Some(QUIET));
        assert_eq!(opening.due(now + QUIET), Some("Connect Mealie"));
    }

    #[test]
    fn an_application_that_never_stops_is_shown_when_the_longest_wait_is_over() {
        let start = Instant::now();
        let mut opening = asked();
        assert_eq!(opening.drew("first", start), None);
        let mut now = start;
        while now < start + LONGEST.saturating_sub(STEP) {
            now += STEP;
            opening.heard(now);
            assert_eq!(opening.due(now), None);
        }
        assert_eq!(opening.due(start + LONGEST), Some("first"));
    }

    #[test]
    fn asking_after_the_first_screen_keeps_nothing() {
        let now = Instant::now();
        let mut opening = Opening::default();
        assert_eq!(opening.drew("first", now), Some("first"));
        opening.asked();
        assert_eq!(opening.drew("second", now), Some("second"));
    }

    #[test]
    fn only_apps_that_wait_for_their_own_state_skip_the_quiet_period() {
        let now = Instant::now();
        for name in ["launcher", "books"] {
            let mut app = Opening::for_app(name);
            app.asked();
            assert_eq!(app.drew("grid", now), Some("grid"));
        }
        let mut browse = Opening::for_app("browser");
        browse.asked();
        assert_eq!(browse.drew("empty", now), None);
    }

    #[test]
    fn only_reading_what_was_saved_is_worth_waiting_for() {
        let key = "place".to_owned();
        assert!(reads_what_was_saved(&StoreRequest::Load {
            key: key.clone()
        }));
        assert!(reads_what_was_saved(&StoreRequest::ShelfList));
        assert!(!reads_what_was_saved(&StoreRequest::Forget { key }));
    }

    #[test]
    fn only_a_way_back_is_answered_on_the_screen_left_behind() {
        assert!(leaves(ActionId::BACK));
        assert!(leaves(ActionId::from_name("back")));
        assert!(!leaves(ActionId::from_name("open-books")));
    }
}
