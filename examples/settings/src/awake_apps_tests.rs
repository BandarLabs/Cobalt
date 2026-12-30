use super::*;
use kobo_policy::awake::{decode, KEY};
use kobo_sdk::{
    action_id, AppRunner, Chrome, Command, DisplayMetrics, StoreError, StoreRequest,
    CLARA_BW_METRICS,
};
use std::collections::{BTreeMap, VecDeque};

/// Settings with the saved state it reads and writes, answered in the order
/// it asks, as the runtime answers it.
struct Reader {
    runner: AppRunner<Settings>,
    kept: BTreeMap<String, Vec<u8>>,
    refusing: bool,
    /// Every list of applications written, by id.
    written: Vec<Vec<String>>,
}

impl Reader {
    fn new(agreed: &str, sleeps_in_place: &str) -> Self {
        Self::on(agreed, sleeps_in_place, CLARA_BW_METRICS)
    }

    fn on(agreed: &str, sleeps_in_place: &str, metrics: DisplayMetrics) -> Self {
        let mut reader = Self {
            runner: AppRunner::with_metrics(Settings::default(), metrics),
            kept: [
                (SLEEP_IN_PLACE_DEFAULT, "on"),
                (SLEEP_IN_PLACE, sleeps_in_place),
                (SLEEP_AFTER, "15"),
                (KEY, agreed),
            ]
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value.as_bytes().to_vec()))
            .collect(),
            refusing: false,
            written: Vec::new(),
        };
        let commands = reader.runner.start();
        reader.answer(commands);
        reader.tap(BATTERY);
        reader
    }

    fn tap(&mut self, action: &str) {
        let commands = self.runner.action(action_id(action));
        self.answer(commands);
    }

    fn answer(&mut self, commands: Vec<Command>) {
        let mut waiting = VecDeque::from(commands);
        while let Some(command) = waiting.pop_front() {
            let Command::Store(request) = command else {
                continue;
            };
            let result = match request {
                StoreRequest::Load { key } => StoreResult::Loaded {
                    value: self.kept.get(&key).cloned(),
                    key,
                },
                StoreRequest::Save { .. } if self.refusing => {
                    StoreResult::Denied(StoreError::BadKey)
                }
                StoreRequest::Save { key, value } => {
                    if key == KEY {
                        let ids = decode(&value).into_iter().map(|app| app.id);
                        self.written.push(ids.collect());
                    }
                    self.kept.insert(key.clone(), value);
                    StoreResult::Saved { key }
                }
                _ => StoreResult::Denied(StoreError::BadKey),
            };
            waiting.extend(self.runner.store_result(result));
        }
    }

    fn screen(&self) -> Screen {
        let context = self.runner.context();
        let app = self.runner.app();
        match app.view {
            View::AwakeApps => app.awake_apps.screen(&context),
            View::Battery => app.battery_for(&context),
            other => panic!("not a page this looks at: {other:?}"),
        }
    }

    fn says(&self, words: &str) -> bool {
        format!("{:?}", self.screen().nodes).contains(words)
    }
}

const TWO: &str = "frame Frame\nmusicstand Music Stand\n";

#[test]
fn battery_lists_what_stays_awake_only_once_something_does() {
    assert!(!Reader::new("", "on").says("Apps that stay awake"));
    let reader = Reader::new(TWO, "on");
    assert!(reader.says("Apps that stay awake"));
    assert!(reader.says("Frame, Music Stand"));
    // Three names are a second line, and in large type a third.
    let reader = Reader::new(&format!("{TWO}birds Birds\n"), "on");
    assert!(reader.says("3 apps"));
}

#[test]
fn a_switch_after_resume_preserves_changes_made_while_settings_was_away() {
    let mut reader = Reader::new(TWO, "on");
    reader.tap(awake_apps::OPEN);
    reader
        .kept
        .insert(KEY.into(), b"frame Frame\nbirds Birds\n".to_vec());
    let commands = reader.runner.resume();
    reader.answer(commands);
    reader.tap("awake-app-0");
    assert_eq!(reader.written, [vec!["birds"]]);
}

#[test]
fn a_reader_that_goes_back_to_the_stock_software_to_sleep_lists_them_too() {
    // The hold keeps that sleep away as well.
    assert!(Reader::new(TWO, "off").says("Apps that stay awake"));
}

#[test]
fn switching_an_app_off_writes_the_list_without_it_and_leaves_it_there_to_switch_back() {
    let mut reader = Reader::new(TWO, "on");
    reader.tap(awake_apps::OPEN);
    reader.tap("awake-app-0");
    assert!(reader.says("Asks before it turns auto-sleep off"));
    reader.tap("awake-app-0");
    assert!(!reader.says("Asks before it turns auto-sleep off"));
    assert_eq!(
        reader.written,
        [vec!["musicstand"], vec!["frame", "musicstand"]]
    );
}

#[test]
fn a_switch_that_could_not_be_saved_goes_back_and_says_so() {
    let mut reader = Reader::new("frame Frame\n", "on");
    reader.tap(awake_apps::OPEN);
    reader.refusing = true;
    reader.tap("awake-app-0");
    assert!(reader.says("Could not be saved"));
    assert!(reader.says("Auto-sleep is off while it is in use"));
    reader.refusing = false;
    reader.tap("awake-app-0");
    assert!(!reader.says("Could not be saved"));
}

#[test]
fn a_second_tap_waits_for_the_first_to_be_kept() {
    let mut reader = Reader::new(TWO, "on");
    reader.tap(awake_apps::OPEN);
    let first = reader.runner.action(action_id("awake-app-0"));
    let second = reader.runner.action(action_id("awake-app-1"));
    let saves = |commands: &[Command]| {
        commands
            .iter()
            .filter(|command| matches!(command, Command::Store(StoreRequest::Save { .. })))
            .count()
    };
    assert_eq!((saves(&first), saves(&second)), (1, 0));
}

#[test]
fn back_from_the_list_is_battery_and_the_row_no_longer_names_what_was_switched_off() {
    let mut reader = Reader::new(TWO, "on");
    reader.tap(awake_apps::OPEN);
    reader.tap("awake-app-0");
    let commands = reader.runner.action(ActionId::BACK);
    reader.answer(commands);
    assert_eq!(reader.runner.app().view, View::Battery);
    assert!(reader.says("Music Stand"));
    assert!(!reader.says("Frame, Music Stand"));
}

/// The fullest Battery page a reader draws.
fn everything_the_gauge_says(percent: u8) -> BatteryDetail {
    BatteryDetail {
        percent: Some(percent),
        status: Some("Not charging".into()),
        health: Some("Good".into()),
        technology: Some("Li-ion".into()),
        decidegrees: Some(250),
        microvolts: Some(3_900_000),
        microamps: Some(-120_000),
        ..BatteryDetail::default()
    }
}

/// Whether Battery & sleep holds the row, and every application on a full
/// list can be reached and switched off, on a panel shaped like `metrics`.
pub(super) fn everything_is_in_reach(metrics: DisplayMetrics) {
    let fits = |screen: &Screen| {
        !screen
            .diagnostics(&metrics, &Chrome::measuring(true))
            .has_errors()
    };
    let agreed = (0..9)
        .map(|index| format!("app{index} An application named {index}"))
        .collect::<Vec<_>>()
        .join("\n");
    let row = action_id(awake_apps::OPEN);
    for (agreed, percent) in [(TWO, None), (TWO, Some(72)), (&agreed, Some(72))] {
        let mut reader = Reader::on(agreed, "on", metrics);
        reader.runner.app_mut().battery = percent.map(everything_the_gauge_says);
        let battery = reader.screen();
        assert!(fits(&battery), "Battery at {metrics:?}");
        assert!(
            battery
                .layout_with(&metrics, &Chrome::measuring(true))
                .rect_of_action(row)
                .is_some(),
            "no way in at {metrics:?}"
        );
    }
    let mut reader = Reader::on(&agreed, "on", metrics);
    reader.tap(awake_apps::OPEN);
    let mut reached = Vec::new();
    for _ in 0..9 {
        let screen = reader.screen();
        assert!(fits(&screen), "{metrics:?}");
        let layout = screen.layout_with(&metrics, &Chrome::measuring(true));
        for index in 0..9 {
            let switch = action_id(&format!("awake-app-{index}"));
            if layout.rect_of_action(switch).is_some() && !reached.contains(&index) {
                reached.push(index);
            }
        }
        reader.tap(MORE);
    }
    assert_eq!(reached, (0..9).collect::<Vec<_>>(), "{metrics:?}");
}
