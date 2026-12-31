//! Browse has a place on the bar and is fetched from the Store. Tapped before
//! it is here, its place asks whether to get it, over Home.

use kobo_sdk::places::{BROWSER, GET_BROWSER};
use kobo_sdk::Place;

use crate::{action_id, ActionId, Context, Launcher, ScreenBuilder, View, ENTRIES, STORE};

const GET: &str = "browse-get";
const LATER: &str = "browse-later";

impl Launcher {
    /// The screen with the question over it, while it is being asked.
    pub(crate) fn under_browse(&self, screen: ScreenBuilder) -> ScreenBuilder {
        if !self.asks_for_browse {
            return screen;
        }
        screen.confirm(
            "Get Browse?",
            "Browse opens websites on your Kobo. It is free, and needs Wi-Fi to download.",
            (GET, "Get"),
            (LATER, "Not now"),
        )
    }

    /// Goes to Browse, or asks about it when it is not on this reader.
    pub(crate) fn go_browse(&mut self, context: &mut Context) {
        if self.is_here(BROWSER) {
            Place::Browse.open(context);
        } else {
            self.ask_for_browse(context);
        }
    }

    /// The bar of another application led here, because there was no Browse
    /// to open. Asked even before the installed list has been read: it was
    /// the runtime that found nothing to start.
    pub(crate) fn ask_for_browse(&mut self, context: &mut Context) {
        if self.welcome.is_some() {
            return;
        }
        self.view = View::Home;
        self.asks_for_browse = true;
        self.show(context);
    }

    /// Answers the question. Returns whether `action` was an answer to it.
    pub(crate) fn browse_action(&mut self, context: &mut Context, action: ActionId) -> bool {
        if !self.asks_for_browse {
            return false;
        }
        self.asks_for_browse = false;
        if action == action_id(GET) {
            self.view = View::Starting(STORE);
            self.show(context);
            context.launch_at(ENTRIES[STORE].name, GET_BROWSER);
            return true;
        }
        self.show(context);
        // A tap beside a question only puts it away.
        action == action_id(LATER) || action == ActionId::BACK
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kobo_sdk::{AppRunner, Command};

    fn launched(commands: &[Command]) -> Vec<&str> {
        commands
            .iter()
            .filter_map(|command| match command {
                Command::Launch(app) => Some(app.as_str()),
                _ => None,
            })
            .collect()
    }

    fn asked() -> AppRunner<Launcher> {
        let mut runner = AppRunner::new(Launcher::default());
        runner.start();
        let commands = runner.action(action_id(Place::Browse.action()));
        assert!(launched(&commands).is_empty(), "nothing opens unasked");
        assert!(runner.app().asks_for_browse);
        runner
    }

    #[test]
    fn a_tap_on_browse_before_it_is_installed_asks_and_get_leads_to_the_store() {
        let mut runner = asked();
        let commands = runner.action(action_id(GET));
        assert_eq!(launched(&commands), ["store#get-browser"]);
        assert!(!runner.app().asks_for_browse);
    }

    #[test]
    fn not_now_and_back_put_the_question_away_and_stay_on_home() {
        for answer in [action_id(LATER), ActionId::BACK] {
            let mut runner = asked();
            assert!(launched(&runner.action(answer)).is_empty());
            assert!(!runner.app().asks_for_browse);
            assert!(matches!(runner.app().view, View::Home));
        }
    }

    #[test]
    fn another_app_whose_bar_found_no_browse_ends_at_the_same_question() {
        let mut runner = AppRunner::new(Launcher::default());
        runner.start();
        runner.open_document(format!("place:{GET_BROWSER}"));
        assert!(runner.app().asks_for_browse);
    }
}
