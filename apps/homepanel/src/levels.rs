//! A light's brightness and a speaker's volume, and the speaker's buttons.
//!
//! A level is asked for in steps, because a slider dragged on a panel that
//! repaints in tenths of a second is always somewhere behind the finger.
use super::{ha, HomePanel, Pending};
use kobo_sdk::{action_id, ActionId, Context, Glyph, Screen, ScreenBuilder, TaskOutcome};

pub const LESS: &str = "level-less";
pub const MORE: &str = "level-more";
const SWITCH: &str = "level-switch";
/// The levels one tap away, for a light.
const PRESETS: [(&str, u32); 4] = [
    ("level-25", 25),
    ("level-50", 50),
    ("level-75", 75),
    ("level-100", 100),
];
/// How many readings a light gets to reach the level it was sent to. Many
/// fade there, and report every level on the way.
const LEVEL_LOOKS: u8 = 2;

/// A level the owner has chosen and no reading has shown yet.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Wanted {
    pub id: String,
    pub percent: u32,
    pub looks: u8,
}

fn is_light(id: &str) -> bool {
    id.starts_with("light.")
}

/// The next level down. A light goes lower than its last ten, for reading at
/// night beside somebody who is asleep.
fn below(light: bool, percent: u32) -> u32 {
    match (light, percent) {
        (true, 0..=5) => 1,
        (true, 6..=10) => 5,
        (true, _) => (percent - 1) / 10 * 10,
        (false, _) => percent.saturating_sub(1) / 5 * 5,
    }
}

fn above(light: bool, percent: u32) -> u32 {
    let next = match (light, percent) {
        (true, 0..5) => 5,
        (true, _) => (percent / 10 + 1) * 10,
        (false, _) => (percent / 5 + 1) * 5,
    };
    next.min(100)
}

impl HomePanel {
    fn level_of(&self, id: &str) -> Option<&ha::Level> {
        self.levels
            .iter()
            .find(|(known, _)| known == id)
            .map(|(_, level)| level)
    }

    /// The level to show: the one just chosen, or else the one last read.
    pub fn percent_of(&self, id: &str) -> Option<u32> {
        self.wanted
            .as_ref()
            .filter(|wanted| wanted.id == id)
            .map(|wanted| wanted.percent)
            .or_else(|| self.level_of(id).map(|level| level.percent))
    }

    pub fn level_screen(&self, id: &str) -> Screen {
        let mut screen = ScreenBuilder::new("homepanel-level").top_bar(self.name_of(id));
        if let Some(line) = self.status_line() {
            screen = screen.secondary(line);
        }
        let screen = if is_light(id) {
            self.light_controls(screen, id)
        } else {
            self.speaker_controls(screen, id)
        };
        self.with_dialog(screen).build()
    }

    fn light_controls(&self, mut screen: ScreenBuilder, id: &str) -> ScreenBuilder {
        let now = self.percent_of(id);
        screen = match now {
            Some(percent) => screen
                .stepper(
                    format!("Brightness {percent}%"),
                    LESS,
                    Glyph::Minus,
                    MORE,
                    Glyph::Plus,
                )
                .stepper_ends(percent > 1, percent < 100)
                .stepper_track(u8::try_from(percent).unwrap_or(100)),
            None => screen.text(self.tile_state(id)),
        };
        let chosen = PRESETS
            .iter()
            .position(|(_, percent)| now == Some(*percent))
            .unwrap_or(PRESETS.len());
        screen
            .segmented(
                chosen,
                PRESETS.map(|(name, percent)| (name, format!("{percent}%"))),
            )
            .bottom_action(
                SWITCH,
                if self.is_on(id) {
                    "Turn off"
                } else {
                    "Turn on"
                },
            )
    }

    fn speaker_controls(&self, mut screen: ScreenBuilder, id: &str) -> ScreenBuilder {
        let Some(level) = self.level_of(id) else {
            return screen
                .text(self.tile_state(id))
                .bottom_action(SWITCH, "Turn on");
        };
        if level.title.is_empty() {
            screen = screen.text(self.tile_state(id));
        } else {
            screen = screen.text(&level.title);
            if !level.source.is_empty() {
                screen = screen.secondary(&level.source);
            }
        }
        let buttons = self.presses(id);
        if !buttons.is_empty() {
            let columns = u8::try_from(buttons.len()).unwrap_or(3);
            screen = screen.controls(
                columns,
                buttons
                    .into_iter()
                    .map(|(name, label, glyph, _)| (name, label, glyph)),
            );
        }
        if level.can_be_set() {
            let percent = self.percent_of(id).unwrap_or(level.percent);
            let muted = if level.muted { ", muted" } else { "" };
            screen = screen
                .stepper(
                    format!("Volume {percent}%{muted}"),
                    LESS,
                    Glyph::VolumeDown,
                    MORE,
                    Glyph::VolumeUp,
                )
                .stepper_ends(percent > 0, percent < 100 || level.muted)
                .stepper_track(u8::try_from(percent).unwrap_or(100));
        }
        if level.can_turn_off() {
            screen = screen.bottom_action(SWITCH, "Turn off");
        }
        screen
    }

    /// The buttons this speaker answers to.
    fn presses(&self, id: &str) -> Vec<(&'static str, &'static str, Glyph, ha::Press)> {
        let Some(level) = self.level_of(id) else {
            return Vec::new();
        };
        let playing = self.is_on(id);
        [
            (
                level.can_go_back(),
                (
                    "press-previous",
                    "Previous",
                    Glyph::Previous,
                    ha::Press::Previous,
                ),
            ),
            (
                playing && level.can_pause(),
                ("press-pause", "Pause", Glyph::Pause, ha::Press::Pause),
            ),
            (
                !playing && level.can_play(),
                ("press-play", "Play", Glyph::Play, ha::Press::Play),
            ),
            (
                level.can_go_on(),
                ("press-next", "Next", Glyph::Next, ha::Press::Next),
            ),
        ]
        .into_iter()
        .filter_map(|(can, button)| can.then_some(button))
        .collect()
    }

    pub fn act_level(&mut self, context: &mut Context, id: &str, action: ActionId) {
        let light = is_light(id);
        let now = self.percent_of(id).unwrap_or(0);
        let preset = PRESETS
            .iter()
            .find(|(name, _)| light && action == action_id(name));
        if action == action_id(LESS) {
            self.want(context, id, below(light, now));
        } else if action == action_id(MORE) {
            // Nobody turns up a speaker they want to stay silent.
            if self.level_of(id).is_some_and(|level| level.muted) {
                let _ = context.spawn(ha::unmute(&self.base, id));
            }
            self.want(context, id, above(light, now));
        } else if let Some((_, percent)) = preset {
            self.want(context, id, *percent);
        } else if action == action_id(SWITCH) {
            let on = if light {
                self.is_on(id)
            } else {
                self.level_of(id).is_some()
            };
            self.switch(context, id, !on);
        } else if let Some((.., press)) = self
            .presses(id)
            .into_iter()
            .find(|(name, ..)| action == action_id(name))
        {
            if let Some(task) = context.spawn(ha::press(&self.base, id, press)) {
                self.task = Some((task, "press"));
            }
        }
    }

    fn switch(&mut self, context: &mut Context, id: &str, on: bool) {
        if let Some(task) = context.spawn(ha::switch(&self.base, id, on)) {
            self.task = Some((task, "service"));
            self.wanted = None;
            let way = if on { "on" } else { "off" };
            self.note = Some(format!("Turning {way} {}…", self.name_of(id)));
            self.pending = Some(Pending {
                id: id.to_owned(),
                before: self.state_of(id).unwrap_or_default().to_owned(),
                looks: LEVEL_LOOKS,
            });
        }
        self.show(context);
    }

    /// Shows the level at once and sends it. Taps that come while one is
    /// being sent only change where it is going, so ten of them on slow Wi-Fi
    /// are two requests and not ten that arrive late.
    fn want(&mut self, context: &mut Context, id: &str, percent: u32) {
        self.wanted = Some(Wanted {
            id: id.to_owned(),
            percent,
            looks: LEVEL_LOOKS,
        });
        self.note = None;
        if self.sending.is_none() {
            self.send_level(context);
        }
        self.show(context);
    }

    fn send_level(&mut self, context: &mut Context) {
        let Some(wanted) = self.wanted.clone() else {
            return;
        };
        let request = if is_light(&wanted.id) {
            ha::set_brightness(&self.base, &wanted.id, wanted.percent)
        } else {
            ha::set_volume(&self.base, &wanted.id, wanted.percent)
        };
        if let Some(task) = context.spawn(request) {
            self.sending = Some((task, wanted));
        } else {
            self.wanted = None;
            self.note = Some("The reader is busy. Try again in a moment.".into());
        }
    }

    /// Takes the answer to a level, and sends the one chosen meanwhile.
    pub fn level_sent(&mut self, context: &mut Context, sent: &Wanted, outcome: &TaskOutcome) {
        match outcome {
            TaskOutcome::Completed(_) => {
                let moved_on = self
                    .wanted
                    .as_ref()
                    .is_some_and(|wanted| (&wanted.id, wanted.percent) != (&sent.id, sent.percent));
                if moved_on {
                    self.send_level(context);
                } else {
                    // A reading asked for before this has the old level.
                    self.task = None;
                    self.fetch(context);
                }
            }
            TaskOutcome::Failed(error) => {
                self.wanted = None;
                self.action_failed(format!("Couldn't set {}", self.name_of(&sent.id)), *error);
            }
            TaskOutcome::Cancelled => self.wanted = None,
        }
        self.show(context);
    }

    /// Takes the levels from a reading. The chosen one goes on being shown
    /// until it is reached or has had its time.
    pub fn read_levels(&mut self, levels: Vec<(String, ha::Level)>) {
        self.levels = levels;
        let Some(wanted) = self.wanted.take() else {
            return;
        };
        let reached = self
            .level_of(&wanted.id)
            .is_some_and(|level| level.percent.abs_diff(wanted.percent) <= 1);
        let looks = wanted.looks - u8::from(self.sending.is_none());
        if !reached && looks > 0 {
            self.wanted = Some(Wanted { looks, ..wanted });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::View;
    use kobo_sdk::{AppRunner, Command, Task, TaskError};

    /// Everything a speaker can be asked for, as Home Assistant numbers it.
    const ALL: u32 = 1 | 4 | 16 | 32 | 256 | 16384;

    fn panel(view: &str) -> AppRunner<HomePanel> {
        let tiles = ["light.desk", "media_player.hall"].map(str::to_owned);
        AppRunner::new(HomePanel {
            view: View::Level(view.to_owned()),
            base: "https://ha.example".into(),
            states: vec![
                (tiles[0].clone(), "on".into()),
                (tiles[1].clone(), "playing".into()),
            ],
            levels: vec![
                (tiles[0].clone(), ha::Level::at(60, 0)),
                (tiles[1].clone(), ha::Level::at(35, ALL)),
            ],
            tiles: tiles.to_vec(),
            ..HomePanel::default()
        })
    }

    fn sent(commands: &[Command]) -> Vec<String> {
        commands
            .iter()
            .filter_map(|command| match command {
                Command::Spawn {
                    work: Task::Post { url, body, .. },
                    ..
                } if url.contains("/services/") => {
                    Some(format!("{} {body}", url.rsplit('/').next()?))
                }
                _ => None,
            })
            .collect()
    }

    fn done() -> TaskOutcome {
        TaskOutcome::Completed(Vec::new())
    }

    #[test]
    fn a_step_lands_on_a_round_level_and_a_lamp_goes_low_enough_for_the_night() {
        let down = |light, from| {
            std::iter::successors(Some(from), |at| Some(below(light, *at)))
                .skip(1)
                .take(4)
                .collect::<Vec<_>>()
        };
        assert_eq!(down(true, 23), [20, 10, 5, 1]);
        assert_eq!(down(true, 1), [1; 4]);
        assert_eq!(down(false, 12), [10, 5, 0, 0]);
        assert_eq!(
            [1, 5, 10, 63, 95, 100].map(|at| above(true, at)),
            [5, 10, 20, 70, 100, 100]
        );
        assert_eq!([0, 33, 99].map(|at| above(false, at)), [5, 35, 100]);
    }

    /// The level is shown at once and the taps after the first are gathered
    /// into one request.
    #[test]
    fn several_quick_taps_are_two_requests_and_end_where_the_owner_stopped() {
        let mut runner = panel("light.desk");
        let more = action_id(MORE);
        assert_eq!(
            sent(&runner.action(more)),
            [r#"turn_on {"entity_id":["light.desk"],"brightness_pct":70}"#]
        );
        assert!(sent(&runner.action(more)).is_empty());
        assert!(sent(&runner.action(more)).is_empty());
        assert_eq!(runner.app().percent_of("light.desk"), Some(90));
        let (task, _) = runner.app().sending.clone().expect("under way");
        assert_eq!(
            sent(&runner.task_outcome(task, done())),
            [r#"turn_on {"entity_id":["light.desk"],"brightness_pct":90}"#]
        );
        let (task, _) = runner.app().sending.clone().expect("the last one");
        assert!(sent(&runner.task_outcome(task, done())).is_empty());
        assert!(runner.app().sending.is_none());
    }

    #[test]
    fn a_lamp_that_fades_does_not_jump_back_on_the_way() {
        let mut runner = panel("light.desk");
        runner.action(action_id("level-25"));
        let (task, _) = runner.app().sending.clone().expect("under way");
        runner.task_outcome(task, done());
        let reading = |at: u32| {
            let level = ha::Level::at(at, 0);
            vec![("light.desk".to_owned(), level)]
        };
        let app = runner.app_mut();
        app.read_levels(reading(48));
        assert_eq!(app.percent_of("light.desk"), Some(25), "still fading");
        app.read_levels(reading(25));
        assert!(app.wanted.is_none());
        // One that never gets there is shown as it is.
        runner.action(action_id("level-100"));
        let (task, _) = runner.app().sending.clone().expect("under way");
        runner.task_outcome(task, done());
        let app = runner.app_mut();
        app.read_levels(reading(25));
        app.read_levels(reading(25));
        assert_eq!(app.percent_of("light.desk"), Some(25));
    }

    #[test]
    fn a_level_that_was_refused_goes_back_and_says_so() {
        let mut runner = panel("light.desk");
        runner.action(action_id(LESS));
        let (task, _) = runner.app().sending.clone().expect("under way");
        runner.task_outcome(task, TaskOutcome::Failed(TaskError::Unreachable));
        assert_eq!(runner.app().percent_of("light.desk"), Some(60));
        let (title, _) = runner.app().dialog.clone().expect("a dialogue");
        assert_eq!(title, "Couldn't set desk");
    }

    #[test]
    fn a_speaker_has_only_the_buttons_it_answers_to() {
        let mut runner = panel("media_player.hall");
        let names = |runner: &AppRunner<HomePanel>| {
            let buttons = runner.app().presses("media_player.hall");
            buttons
                .into_iter()
                .map(|button| button.1)
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&runner), ["Previous", "Pause", "Next"]);
        assert_eq!(
            sent(&runner.action(action_id("press-pause"))),
            [r#"media_pause {"entity_id":["media_player.hall"]}"#]
        );
        "paused".clone_into(&mut runner.app_mut().states[1].1);
        assert_eq!(names(&runner), ["Previous", "Play", "Next"]);
        runner.app_mut().levels[1].1 = ha::Level::at(35, 4);
        assert!(names(&runner).is_empty());
        assert!(sent(&runner.action(action_id("press-next"))).is_empty());
    }

    #[test]
    fn turning_up_a_muted_speaker_lets_it_be_heard() {
        let mut runner = panel("media_player.hall");
        runner.app_mut().levels[1].1.muted = true;
        assert_eq!(
            sent(&runner.action(action_id(MORE))),
            [
                r#"volume_mute {"entity_id":["media_player.hall"],"is_volume_muted":false}"#,
                r#"volume_set {"entity_id":["media_player.hall"],"volume_level":0.4}"#
            ]
        );
    }

    #[test]
    fn a_light_is_switched_outright_and_a_level_turns_one_on() {
        let mut runner = panel("light.desk");
        assert!(sent(&runner.action(action_id(SWITCH)))[0].starts_with("turn_off "));
        let app = runner.app_mut();
        app.levels.clear();
        "off".clone_into(&mut app.states[0].1);
        assert_eq!(
            sent(&runner.action(action_id("level-50"))),
            [r#"turn_on {"entity_id":["light.desk"],"brightness_pct":50}"#]
        );
    }
}
