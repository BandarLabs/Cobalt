//! What a tap does on every page but the clock itself.

use crate::edit::{Draft, METHODS};
use crate::face::Kind;
use crate::keep::{Outcome, MOST_OWN};
use crate::presets::{self, Group};
use crate::screens::{
    correct_name, game_name, plate_name, CORRECTIONS, GROUPS, LAYOUTS, OUTCOMES, PACES, WARNINGS,
};
use crate::timing::Player;
use crate::{ChessClock, Naming, Page, Tab};
use kobo_sdk::keyboard::TextEntry;
use kobo_sdk::{action_id, ActionId, Context};

impl ChessClock {
    /// A tap on any page but the clock.
    pub fn act(&mut self, context: &mut Context, action: ActionId, now: u64) {
        let is = |name: &str| action == action_id(name);
        if action == ActionId::BACK {
            self.removed = None;
            self.back();
            return;
        }
        if self.page == Page::Home && !is("put-back") {
            self.removed_clock = None;
        }
        if is("settings") {
            self.go(Page::Settings);
            return;
        }
        match self.page {
            Page::Home => self.act_home(context, action, now),
            Page::Menu => self.act_menu(context, action, now),
            Page::Correct => {
                for (by, name, _) in CORRECTIONS {
                    if is(name) {
                        self.correction = by;
                    }
                }
                let by = self.correction;
                for player in Player::BOTH {
                    for (more, by) in [(false, -by), (true, by)] {
                        if is(correct_name(player, more)) {
                            if let Some(record) = &mut self.record {
                                record.game.adjust(player, by);
                            }
                            self.write_game(now);
                        }
                    }
                }
            }
            Page::Result(which) => self.act_result(context, action, which, now),
            Page::Games => self.act_games(context, action),
            Page::Settings => self.act_settings(context, action, now),
            Page::Edit => self.act_edit(context, action),
            Page::Board => {}
        }
    }

    fn act_home(&mut self, context: &mut Context, action: ActionId, now: u64) {
        let is = |name: &str| action == action_id(name);
        let group = self.settings.group;
        let many = self.clocks(group).len();
        if is("go-on") {
            self.go_from_home(Page::Board);
        } else if is("put-back") {
            if let Some((at, clock)) = self.removed_clock.take() {
                self.settings.own.insert(at.min(many), clock);
                self.settings.group = Group::Own;
                self.settings.chosen[2] = at.min(many);
                self.write_settings(context);
            }
        } else if is("games") {
            self.games_page = 0;
            self.go(Page::Games);
        } else if is("set") {
            if let Some(clock) = self.chosen() {
                self.set_up(context, clock, now);
            }
        } else if is("change") {
            if let Some(clock) = self.chosen() {
                let at = self.settings.chosen[2].min(many.saturating_sub(1));
                self.draft = Some(Draft::of(clock, (group == Group::Own).then_some(at)));
                self.go(Page::Edit);
            }
        } else if let Some((group, ..)) = GROUPS.iter().find(|(_, name, _)| is(name)) {
            self.settings.group = *group;
            self.write_settings(context);
        } else if let Some(at) = (0..many).find(|at| is(&plate_name(*at))) {
            self.settings.chosen[Self::place_of(group)] = at;
            self.write_settings(context);
        } else if group == Group::Own && is(&plate_name(many)) {
            let mut clock = presets::chess().swap_remove(4);
            clock.name = format!("Clock {}", many + 1);
            self.draft = Some(Draft::of(clock, None));
            self.go(Page::Edit);
        }
    }

    fn act_menu(&mut self, context: &mut Context, action: ActionId, now: u64) {
        let is = |name: &str| action == action_id(name);
        if is("board") {
            self.back();
        } else if is("correct") {
            self.go(Page::Correct);
        } else if is("end") {
            self.go(Page::Result(None));
        } else if is("again") {
            self.play_again(context, now);
        } else if is("undo") || is("take-back") {
            let done = self.record.as_mut().is_some_and(|record| {
                if is("undo") {
                    record.game.undo_press()
                } else {
                    record.game.back_one_move()
                }
            });
            if done {
                self.write_game(now);
                self.back();
            }
        }
    }

    /// The same clock from the start, with the same players.
    fn play_again(&mut self, context: &mut Context, now: u64) {
        if let Some(clock) = self.record.as_ref().map(|record| record.clock.clone()) {
            self.set_up(context, clock, now);
        }
    }

    fn act_result(
        &mut self,
        context: &mut Context,
        action: ActionId,
        which: Option<usize>,
        now: u64,
    ) {
        let is = |name: &str| action == action_id(name);
        if let Some((outcome, _)) = OUTCOMES.iter().find(|(_, name)| is(name)) {
            let record = match which {
                Some(at) => self.games.get_mut(at),
                None => self.record.as_mut(),
            };
            if let Some(record) = record {
                let by_time = record
                    .game
                    .fell()
                    .map(|player| Outcome::Won(player.other()));
                record.outcome = *outcome;
                record.by_flag = by_time == Some(*outcome);
            }
            if which.is_some() {
                self.write_games(context);
            } else {
                self.write_game(now);
            }
        } else if is("again") {
            self.play_again(context, now);
        } else if is("done") {
            self.file_away(context);
            self.write_game(now);
            self.go_from_home(Page::Home);
        } else if let Some(at) = which.filter(|at| is("remove") && *at < self.games.len()) {
            self.removed = Some((at, self.games.remove(at)));
            self.write_games(context);
            self.back();
        }
    }

    fn act_games(&mut self, context: &mut Context, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        if is("put-back") {
            if let Some((at, record)) = self.removed.take() {
                self.games.insert(at.min(self.games.len()), record);
                self.write_games(context);
            }
        } else if is("next") || is("previous") {
            self.turn_page(is("next"));
        } else if let Some(at) = (0..self.games.len()).find(|at| is(&game_name(*at))) {
            self.removed = None;
            self.go(Page::Result(Some(at)));
        }
    }

    fn act_settings(&mut self, context: &mut Context, action: ActionId, now: u64) {
        let is = |name: &str| action == action_id(name);
        for (tab, name) in [
            (Tab::Look, "tab-look"),
            (Tab::Play, "tab-play"),
            (Tab::Players, "tab-players"),
        ] {
            if is(name) {
                self.tab = tab;
                return;
            }
        }
        let settings = &mut self.settings;
        for (layout, name, _) in LAYOUTS {
            if is(name) {
                settings.layout = layout;
            }
        }
        for (pace, name, _) in PACES {
            if is(name) {
                settings.pace = pace;
            }
        }
        for (warn, name, _) in WARNINGS {
            if is(name) {
                settings.warn = warn;
            }
        }
        if is("figures") {
            settings.kind = Kind::Figures;
        } else if is("dials") {
            settings.kind = Kind::Dials;
        } else if is("moves") {
            settings.moves = !settings.moves;
        } else if is("whole") {
            settings.whole = !settings.whole;
        } else if is("buttons") {
            settings.buttons = !settings.buttons;
        } else if is("sides") {
            settings.white_second = !settings.white_second;
        } else if is("freeze") {
            settings.freeze = !settings.freeze;
            if let Some(record) = &mut self.record {
                record.game.set_freeze(self.settings.freeze);
            }
            self.write_game(now);
        } else if is("swap-names") {
            settings.names.swap(0, 1);
            if let Some(record) = &mut self.record {
                record.names.swap(0, 1);
            }
            self.write_game(now);
        } else {
            for (player, name) in [(Player::White, "name-white"), (Player::Black, "name-black")] {
                if is(name) {
                    self.naming = Some(Naming::Player(player));
                    self.entry = TextEntry::new();
                    self.entry
                        .open_with(self.settings.names[player.index()].clone());
                }
            }
        }
        self.write_settings(context);
    }

    fn act_edit(&mut self, context: &mut Context, action: ActionId) {
        let is = |name: &str| action == action_id(name);
        let Some(draft) = &mut self.draft else {
            return;
        };
        for tab in 0..3 {
            if is(&format!("edit-{tab}")) {
                draft.tab = tab;
                return;
            }
        }
        for place in 0..METHODS.len() {
            if is(&format!("method-{place}")) {
                draft.set_method(place);
                return;
            }
        }
        for up in [false, true] {
            let end = if up { "more" } else { "less" };
            let stepped = |name: &str| is(&format!("{name}-{end}"));
            if stepped("both") {
                draft.step_time(None, up);
            } else if stepped("white") {
                draft.step_time(Some(Player::White), up);
            } else if stepped("black") {
                draft.step_time(Some(Player::Black), up);
            } else if stepped("each") {
                draft.step_each(up);
            } else if stepped("many") {
                draft.step_many(up);
            } else if stepped("after") {
                draft.step_stage(true, up);
            } else if stepped("add") {
                draft.step_stage(false, up);
            }
        }
        if is("odds") {
            draft.toggle_odds();
        } else if is("stage") {
            draft.toggle_stage();
        } else if is("black-first") {
            draft.clock.first = draft.clock.first.other();
        } else if is("name-clock") {
            self.naming = Some(Naming::Clock);
            self.entry = TextEntry::new();
            // The name a new clock starts with was not chosen by anybody.
            let name = draft.replaces.map(|_| draft.clock.name.clone());
            self.entry.open_with(name.unwrap_or_default());
        } else if is("keep-clock") {
            let own = &mut self.settings.own;
            let at = match draft.replaces.filter(|at| *at < own.len()) {
                Some(at) => {
                    own[at] = draft.clock.clone();
                    at
                }
                None if own.len() >= MOST_OWN => {
                    draft.full = true;
                    return;
                }
                None => {
                    own.push(draft.clock.clone());
                    own.len() - 1
                }
            };
            self.settings.group = Group::Own;
            self.settings.chosen[2] = at;
            self.write_settings(context);
            self.back();
        } else if is("delete-clock") {
            if let Some(at) = draft.replaces.filter(|at| *at < self.settings.own.len()) {
                self.removed_clock = Some((at, self.settings.own.remove(at)));
                self.write_settings(context);
                self.back();
            }
        }
    }
}
