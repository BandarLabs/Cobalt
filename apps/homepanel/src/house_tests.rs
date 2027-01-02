//! Doors, what is on, and staying awake: what a tap sends, and what it does
//! not send until the owner has answered.
use super::*;
use kobo_sdk::{AppRunner, Command, Task};
use kobo_ui::{Chrome, DisplayMetrics, TextScale, CLARA_BW_METRICS};

fn house() -> AppRunner<HomePanel> {
    let state = |id: &str, state: &str| (id.to_owned(), state.to_owned());
    AppRunner::new(HomePanel {
        view: View::Grid,
        base: "https://ha.example".into(),
        tiles: ["light.desk", "lock.front", "cover.garage", "cover.blind"]
            .map(str::to_owned)
            .to_vec(),
        states: vec![
            state("light.desk", "on"),
            state("lock.front", "locked"),
            state("cover.garage", "closed"),
            state("cover.blind", "closed"),
        ],
        kinds: vec![
            state("cover.garage", "garage"),
            state("cover.blind", "blind"),
        ],
        ..HomePanel::default()
    })
}

/// The last part of every address a set of commands posts to.
fn sent(commands: &[Command]) -> Vec<String> {
    commands
        .iter()
        .filter_map(|command| match command {
            Command::Spawn {
                work: Task::Post { url, body, .. },
                ..
            } => Some(format!(
                "{} {body}",
                url.trim_start_matches("https://ha.example/api/")
            )),
            _ => None,
        })
        .collect()
}

fn answer(runner: &mut AppRunner<HomePanel>, bytes: &[u8]) -> Vec<Command> {
    let (task, _) = runner.app().task.expect("something was asked");
    runner.task_outcome(task, TaskOutcome::Completed(bytes.to_vec()))
}

fn awake_for(commands: &[Command]) -> Option<u32> {
    commands.iter().find_map(|command| match command {
        Command::Device(DeviceRequest::KeepAwake { seconds }) => Some(*seconds),
        _ => None,
    })
}

#[test]
fn a_door_is_not_opened_until_the_owner_says_so() {
    for (tile, title, service) in [
        ("lock.front", "Unlock front?", "services/lock/unlock"),
        ("cover.garage", "Open garage?", "services/cover/open_cover"),
    ] {
        let mut runner = house();
        let tap = action_id(&format!("tile.{tile}"));
        assert!(sent(&runner.action(tap)).is_empty(), "{tile}");
        let screen = runner.app().grid(&runner.context());
        assert_eq!(screen.overlay.expect("a question").title, title);
        // Cancel and Back both leave the door alone.
        for way_out in [action_id(ASK_NO), ActionId::BACK] {
            assert!(sent(&runner.action(way_out)).is_empty());
            assert!(runner.app().asking.is_none());
            assert!(runner.app().view == View::Grid);
            runner.action(tap);
        }
        assert_eq!(
            sent(&runner.action(action_id(ASK_YES))),
            [format!(r#"{service} {{"entity_id":["{tile}"]}}"#)]
        );
    }
}

#[test]
fn closing_locking_and_blinds_take_one_tap() {
    let mut runner = house();
    for state in &mut runner.app_mut().states {
        match state.0.as_str() {
            "lock.front" => "unlocked".clone_into(&mut state.1),
            "cover.garage" => "open".clone_into(&mut state.1),
            _ => {}
        }
    }
    for (tile, service) in [
        ("lock.front", "services/lock/lock"),
        ("cover.garage", "services/cover/close_cover"),
        ("cover.blind", "services/cover/open_cover"),
    ] {
        let sent = sent(&runner.action(action_id(&format!("tile.{tile}"))));
        assert!(sent[0].starts_with(service), "{sent:?}");
        assert!(runner.app().asking.is_none());
    }
}

#[test]
fn a_question_about_a_door_somebody_else_has_opened_is_withdrawn() {
    let mut runner = house();
    runner.action(action_id(BACK));
    runner.action(action_id("tile.cover.garage"));
    assert!(runner.app().asking.is_some());
    answer(
        &mut runner,
        br#"[{"id":"cover.garage","s":"open","a":{}},{"on":0}]"#,
    );
    assert!(runner.app().asking.is_none());
}

/// A garage door with no sensor for moving reads "closed" until it is up, and
/// the first reading, a moment after the tap, used to be called a failure.
#[test]
fn a_slow_door_gets_time_to_move_before_it_is_called_stuck() {
    const SHUT: &[u8] = br#"[{"id":"cover.garage","s":"closed","a":{"dc":"garage"}},{"on":0}]"#;
    let mut runner = house();
    runner.action(action_id("tile.cover.garage"));
    runner.action(action_id(ASK_YES));
    answer(&mut runner, b"[]");
    for _ in 1..DOOR_LOOKS {
        answer(&mut runner, SHUT);
        assert!(runner.app().dialog.is_none());
        assert_eq!(runner.app().note.as_deref(), Some("Opening garage…"));
        runner.action(action_id(BACK));
    }
    answer(&mut runner, SHUT);
    let (title, _) = runner.app().dialog.clone().expect("a dialogue");
    assert_eq!(title, "garage did not change");
}

#[test]
fn everything_off_sends_one_request_for_each_way_of_turning_things_off() {
    let mut runner = house();
    let asked = sent(&runner.action(action_id(WHATS_ON)));
    assert!(asked[0].starts_with("template"), "{asked:?}");
    answer(
        &mut runner,
        br#"[["light.desk","Desk lamp","off"],["fan.hall","Hall fan","off"],["media_player.hall","Hall speaker","pause"]]"#,
    );
    assert_eq!(
        sent(&runner.action(action_id(REST_ALL))),
        [r#"services/homeassistant/turn_off {"entity_id":["light.desk","fan.hall"]}"#]
    );
    // A second tap while the first is still going sends nothing more.
    assert!(sent(&runner.action(action_id(REST_ALL))).is_empty());
    let task = runner.app().rest_task.expect("under way");
    let next = runner.task_outcome(task, TaskOutcome::Completed(Vec::new()));
    assert_eq!(
        sent(&next),
        [r#"services/media_player/media_pause {"entity_id":["media_player.hall"]}"#]
    );
    let task = runner.app().rest_task.expect("the speaker");
    runner.task_outcome(task, TaskOutcome::Completed(Vec::new()));
    assert_eq!(runner.app().running.as_deref(), Some(&[][..]));
    assert_eq!(runner.app().on_count, Some(0));
}

/// Going back and tapping a lamp while the house is being turned off must not
/// leave the speakers playing.
#[test]
fn a_tap_on_a_tile_does_not_cut_everything_off_short() {
    let mut runner = house();
    runner.action(action_id(WHATS_ON));
    answer(
        &mut runner,
        br#"[["light.desk","Desk lamp","off"],["media_player.hall","Hall speaker","stop"]]"#,
    );
    runner.action(action_id(REST_ALL));
    let task = runner.app().rest_task.expect("under way");
    runner.action(ActionId::BACK);
    runner.action(action_id("tile.light.desk"));
    let next = sent(&runner.task_outcome(task, TaskOutcome::Completed(Vec::new())));
    assert!(next[0].contains("media_stop"), "{next:?}");
}

/// Coming back to the list half way through must not call the house quiet
/// while the speaker is still playing.
#[test]
fn opening_the_list_again_while_things_are_turned_off_keeps_what_is_left() {
    for (outcome, left) in [
        (TaskOutcome::Completed(Vec::new()), 1),
        (TaskOutcome::Failed(TaskError::Unreachable), 2),
    ] {
        let mut runner = house();
        runner.action(action_id(WHATS_ON));
        answer(
            &mut runner,
            br#"[["light.desk","Desk lamp","off"],["media_player.hall","Hall speaker","stop"]]"#,
        );
        runner.action(action_id(REST_ALL));
        let task = runner.app().rest_task.expect("under way");
        runner.action(ActionId::BACK);
        runner.action(action_id(WHATS_ON));
        assert_eq!(runner.app().running.as_ref().map(Vec::len), Some(2));
        runner.task_outcome(task, outcome);
        assert_eq!(runner.app().running.as_ref().map(Vec::len), Some(left));
        assert_eq!(runner.app().on_count, Some(left));
    }
}

#[test]
fn one_thing_can_be_turned_off_and_a_refusal_keeps_the_rest_listed() {
    let mut runner = house();
    runner.action(action_id(WHATS_ON));
    answer(
        &mut runner,
        br#"[["light.desk","Desk lamp","off"],["fan.hall","Hall fan","off"]]"#,
    );
    let request = sent(&runner.action(action_id("rest.fan.hall")));
    assert!(request[0].ends_with(r#"{"entity_id":["fan.hall"]}"#));
    let task = runner.app().rest_task.expect("under way");
    runner.task_outcome(task, TaskOutcome::Completed(Vec::new()));
    assert_eq!(runner.app().note.as_deref(), Some("Hall fan is off."));
    runner.action(action_id("rest.light.desk"));
    let task = runner.app().rest_task.expect("under way");
    runner.task_outcome(task, TaskOutcome::Failed(TaskError::Unreachable));
    assert!(runner.app().dialog.is_some());
    assert_eq!(runner.app().running.as_ref().map(Vec::len), Some(1));
}

#[test]
fn only_what_is_switched_on_is_filled_in() {
    let mut runner = house();
    runner.app_mut().states = [
        ("light.desk", "on"),
        ("media_player.hall", "playing"),
        ("automation.night", "on"),
        ("binary_sensor.door", "on"),
        ("light.hall", "off"),
    ]
    .map(|(id, state)| (id.to_owned(), state.to_owned()))
    .to_vec();
    let on = |id| runner.app().is_on(id);
    assert!(on("light.desk") && on("media_player.hall"));
    assert!(!on("automation.night") && !on("binary_sensor.door") && !on("light.hall"));
}

#[test]
fn the_reader_is_kept_awake_only_while_the_panel_is_open_and_wanted() {
    let mut runner = house();
    assert_eq!(awake_for(&runner.resume()), None);
    runner.action(action_id(SETTINGS));
    assert_eq!(awake_for(&runner.action(action_id(AWAKE))), Some(60));
    // From any screen of the panel, not only the tiles.
    assert_eq!(
        awake_for(&runner.lifecycle(kobo_sdk::Lifecycle::Foreground)),
        Some(60)
    );
    let left = runner.lifecycle(kobo_sdk::Lifecycle::Background);
    assert!(left.contains(&Command::Device(DeviceRequest::AllowSleep)));
    let off = runner.action(action_id(AWAKE));
    assert!(off.contains(&Command::Device(DeviceRequest::AllowSleep)));
    assert_eq!(awake_for(&runner.resume()), None);
}

/// The reader asks its owner the first time an app wants it awake. The
/// battery running low is not their answer, so the switch stays on for when
/// the charger is back.
#[test]
fn a_no_to_staying_awake_turns_the_switch_off_and_a_low_battery_does_not() {
    for (reason, stays_on, says) in [
        (DenyReason::PolicyRejected, false, "You said no."),
        (DenyReason::WithheldForBattery, true, "Off until"),
        (DenyReason::Unsupported, true, "cannot stay awake"),
    ] {
        let mut runner = house();
        runner.action(action_id(SETTINGS));
        runner.action(action_id(AWAKE));
        assert!(runner.app().awake_summary().starts_with("While the panel"));
        runner.device_result(DeviceResult::Denied(reason));
        assert_eq!(runner.app().awake, stays_on, "{reason:?}");
        assert!(runner.app().awake_summary().contains(says), "{reason:?}");
    }
}

#[test]
fn the_question_and_the_list_fit_at_every_text_size_held_either_way() {
    for text_scale in TextScale::STEPS {
        for (width, height) in [(1072, 1448), (1448, 1072)] {
            let metrics = DisplayMetrics {
                width,
                height,
                text_scale,
                ..CLARA_BW_METRICS
            };
            let fits = |screen: &Screen| {
                let found = screen.diagnostics(&metrics, &Chrome::measuring(true));
                assert!(
                    !found.has_errors(),
                    "{:?} {metrics:?}: {:#?}",
                    screen.id,
                    found.issues
                );
            };
            let context = AppRunner::with_metrics(HomePanel::default(), metrics).context();
            let mut app = HomePanel {
                asking: Some(("cover.the_big_garage_door".into(), ha::Move::Open)),
                note: Some("Turning everything off…".into()),
                running: Some(
                    (0..30)
                        .map(|n| ha::Running {
                            id: format!("light.{n}"),
                            name: format!("Living room ceiling light {n:02}"),
                            rest: ha::Rest::Off,
                        })
                        .collect(),
                ),
                ..HomePanel::default()
            };
            app.tiles = (0..12).map(|n| format!("light.{n}")).collect();
            for page in 0..app.grid_pages(&context).len() {
                app.grid_page = page;
                fits(&app.grid(&context));
            }
            app.asking = None;
            let pages = app.on_now_pages(&context);
            assert_eq!(pages.iter().flatten().count(), 30);
            for page in 0..pages.len() {
                app.running_page = page;
                fits(&app.on_now(&context));
            }
        }
    }
}

/// The drawn page is never scaled to fit, which would blur its words, and a
/// question over it does not move a tile.
#[test]
fn drawn_tiles_are_shown_at_their_own_size_at_every_text_size_held_either_way() {
    for text_scale in TextScale::STEPS {
        for (width, height) in [(1072, 1448), (1448, 1072)] {
            for wall in [false, true] {
                let metrics = DisplayMetrics {
                    width,
                    height,
                    text_scale,
                    ..CLARA_BW_METRICS
                };
                let context = AppRunner::with_metrics(HomePanel::default(), metrics).context();
                let mut app = HomePanel {
                    wall,
                    tiles: (0..12).map(|n| format!("light.{n}")).collect(),
                    ..HomePanel::default()
                };
                let plan = app.tile_plan(&context);
                let pages = app.tiles.len().div_ceil(plan.most);
                let mut shown = 0;
                for page in 0..pages {
                    app.grid_page = page;
                    let cells = app.cells(&plan);
                    shown += cells.len();
                    let first = action_id(&format!("tile.{}", cells[0].id));
                    app.faces.sheet = Some(face::Sheet::held(plan, cells));
                    let place = |app: &HomePanel| {
                        let screen = app.grid(&context);
                        let found = screen.diagnostics(&metrics, &Chrome::measuring(true));
                        assert!(!found.has_errors(), "{metrics:?}: {:#?}", found.issues);
                        screen.layout_with(&metrics, &Chrome::measuring(true))
                    };
                    let layout = place(&app);
                    let drawn = layout
                        .nodes
                        .iter()
                        .find(|node| matches!(node.kind, kobo_ui::LayoutKind::Picture(_)))
                        .expect("the tiles");
                    let source = app.faces.sheet.as_ref().unwrap().picture.source;
                    assert_eq!(
                        (
                            drawn.rect.width.unsigned_abs(),
                            drawn.rect.height.unsigned_abs()
                        ),
                        source,
                        "{metrics:?} {wall}"
                    );
                    app.asking = Some(("lock.front".into(), ha::Move::Unlock));
                    assert_eq!(
                        place(&app).rect_of_action(first),
                        layout.rect_of_action(first)
                    );
                    app.asking = None;
                }
                assert_eq!(shown, 12, "every tile is on one page");
            }
        }
    }
}

#[test]
fn a_tile_says_the_name_the_state_and_whether_it_is_on() {
    let runner = house();
    let app = runner.app();
    let cells = app.cells(&app.tile_plan(&runner.context()));
    let said: Vec<_> = cells
        .iter()
        .map(|cell| (cell.name.as_str(), cell.state.as_str(), cell.on))
        .collect();
    assert_eq!(
        said,
        [
            ("desk", "On", true),
            ("front", "Locked", false),
            ("garage", "Closed", false),
            ("blind", "Closed", false),
        ]
    );
}
