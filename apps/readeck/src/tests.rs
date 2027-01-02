use super::*;
use kobo_sdk::{AppRunner, Command, Node, StoreError, StoreRequest, TaskError, CLARA_BW_METRICS};

const ORIGIN: &str = "https://read.example";
const ID: &str = "0123456789ABCDEFGH";
fn last_screen(commands: &[Command]) -> &Screen {
    commands
        .iter()
        .rev()
        .find_map(|c| {
            if let Command::SetScreen(s) = c {
                Some(s)
            } else {
                None
            }
        })
        .expect("screen")
}
fn key(screen: &Screen, label: &str) -> ActionId {
    screen
        .nodes
        .iter()
        .find_map(|node| match node {
            Node::Rows { rows, .. } => rows
                .iter()
                .find_map(|row| (row.title == label).then_some(row.action)),
            Node::Grid { cells, .. } => cells
                .iter()
                .find_map(|c| (c.label == label).then_some(c.action)),
            Node::Button {
                action,
                label: text,
                ..
            } => (text == label).then_some(*action),
            _ => None,
        })
        .expect("visible action")
}
fn spawned(commands: &[Command]) -> (TaskId, &Task) {
    commands
        .iter()
        .find_map(|c| {
            if let Command::Spawn { task, work } = c {
                Some((*task, work))
            } else {
                None
            }
        })
        .expect("spawn")
}
/// Fails a task the way the runtime does: a retryable failure is retried once
/// after a nap before the app hears of it.
fn fail(runner: &mut AppRunner<Readeck>, task: TaskId, error: TaskError) -> Vec<Command> {
    let commands = runner.task_outcome(task, TaskOutcome::Failed(error));
    let Some((nap, Task::Sleep { .. })) = commands.iter().find_map(|c| match c {
        Command::Spawn { task, work } => Some((*task, work)),
        _ => None,
    }) else {
        return commands;
    };
    let again = runner.task_outcome(nap, TaskOutcome::Completed(Vec::new()));
    runner.task_outcome(spawned(&again).0, TaskOutcome::Failed(error))
}
fn no_spawn(commands: &[Command]) {
    assert!(!commands.iter().any(|c| matches!(c, Command::Spawn { .. })));
}
fn batch(count: usize, readable: bool) -> Vec<u8> {
    format!("[{}]", (0..count).map(|i| format!(r#"{{"id":"{i:018}","title":"Article {i}","has_article":{readable},"authors":["A Writer"],"reading_time":4}}"#)).collect::<Vec<_>>().join(",")).into_bytes()
}
fn configured() -> (AppRunner<Readeck>, Vec<Command>) {
    let mut runner = AppRunner::new(Readeck::default());
    no_spawn(&runner.start());
    let commands = runner.store_result(StoreResult::Loaded {
        key: SERVER.into(),
        value: Some(ORIGIN.as_bytes().to_vec()),
    });
    runner.store_result(StoreResult::Loaded {
        key: SCALE.into(),
        value: None,
    });
    runner.store_result(StoreResult::Loaded {
        key: kobo_sdk::cache_key(inbox_key(ORIGIN)),
        value: None,
    });
    (runner, commands)
}
fn loaded() -> AppRunner<Readeck> {
    let (mut runner, commands) = configured();
    runner.task_outcome(spawned(&commands).0, TaskOutcome::Completed(batch(3, true)));
    runner.store_result(StoreResult::Saved {
        key: kobo_sdk::cache_key(inbox_key(ORIGIN)),
    });
    runner
}
fn read(runner: &mut AppRunner<Readeck>) -> Vec<Command> {
    let commands = runner.action(action_id("article-0"));
    no_spawn(&commands);
    let id = runner.app_mut().open.clone().unwrap();
    let commands = runner.store_result(StoreResult::Loaded {
        key: place_key(ORIGIN, &id),
        value: None,
    });
    no_spawn(&commands);
    let commands = runner.store_result(StoreResult::Loaded {
        key: kobo_sdk::cache_key(kept_key(ORIGIN, &id)),
        value: None,
    });
    let (task, work) = spawned(&commands);
    assert!(
        matches!(work, Task::Fetch { credential: Some(c), .. } if c == &Credential::bearer("readeck"))
    );
    let mut commands = runner.task_outcome(
        task,
        TaskOutcome::Completed(
            format!(
                "<article>{}</article>",
                "<p>A paragraph for a long readable article, with words to wrap across lines.</p>"
                    .repeat(100)
            )
            .into_bytes(),
        ),
    );
    assert!(
        commands.iter().any(|c| matches!(c, Command::Store(StoreRequest::Save { key, .. }) if *key == kobo_sdk::cache_key(kept_key(ORIGIN, &id)))),
        "an opened article is kept for reading offline"
    );
    commands.extend(runner.store_result(StoreResult::Saved {
        key: kobo_sdk::cache_key(kept_key(ORIGIN, &id)),
    }));
    commands
}
/// Searches on the runtime's keyboard, as the owner does.
fn search(runner: &mut AppRunner<Readeck>, query: &str) -> Vec<Command> {
    runner.action(action_id("search"));
    runner.type_text(query)
}
/// Types the address of a server, and answers as one that has no sign-in for
/// a phone, which leaves the token to be typed.
fn enter_address(runner: &mut AppRunner<Readeck>, origin: &str) -> Vec<Command> {
    runner.action(action_id("settings"));
    runner.action(action_id("server-address"));
    let commands = runner.type_text(origin);
    let (task, work) = spawned(&commands);
    assert!(
        matches!(work, Task::Post { url, credential: None, .. } if url.ends_with("/api/oauth/client")),
        "{work:?}"
    );
    fail(runner, task, TaskError::NotFound)
}
fn enter_token(runner: &mut AppRunner<Readeck>, origin: &str) -> Vec<Command> {
    let commands = enter_address(runner, origin);
    assert!(
        format!("{:?}", last_screen(&commands)).contains("Enter account key"),
        "a server without a sign-in for phones is asked for a token"
    );
    // The token is typed on the runtime's keyboard and kept by the runtime.
    // Readeck says only where it goes.
    runner.action(action_id("credential.enter"))
}
/// The runtime's answer to the token field, and the check that reports the
/// token saved.
fn saved(runner: &mut AppRunner<Readeck>) -> Vec<Command> {
    let commands = runner.answer_text(kobo_sdk::TextOutcome::Saved);
    let names = commands
        .iter()
        .find_map(|c| match c {
            Command::Device(DeviceRequest::CheckSecrets { names }) => Some(names.clone()),
            _ => None,
        })
        .expect("the save is confirmed");
    runner.device_result(DeviceResult::Secrets { present: names })
}
#[test]
fn computer_saved_token_saves_only_address_before_fetching() {
    let mut runner = loaded();
    runner.action(action_id("settings"));
    runner.app_mut().draft = "https://second.example/library/".into();
    let commands = runner.action(action_id("saved-token"));
    no_spawn(&commands);
    assert!(!commands
        .iter()
        .any(|c| matches!(c, Command::Device(DeviceRequest::SetServerSecret { .. }))));
    assert!(commands.iter().any(|c| matches!(c, Command::Store(StoreRequest::Save { key, value }) if key == SERVER && value == b"https://second.example/library")));
    let commands = runner.store_result(StoreResult::Saved { key: SERVER.into() });
    assert!(
        matches!(spawned(&commands).1, Task::Fetch { url, credential: Some(c), .. } if url.starts_with("https://second.example/library/") && c == &Credential::bearer("readeck"))
    );
}

#[test]
fn saved_token_does_not_bypass_server_validation() {
    for server in [
        "http://unsafe.example",
        "https:///path",
        "https://:443/path",
        "https://read.example:bad/path",
    ] {
        let mut runner = loaded();
        runner.action(action_id("settings"));
        runner.app_mut().draft = server.into();
        let commands = runner.action(action_id("saved-token"));
        no_spawn(&commands);
        assert!(
            !commands
                .iter()
                .any(|c| matches!(c, Command::Store(StoreRequest::Save { .. }))),
            "{server}"
        );
        assert!(runner.app_mut().address_error.is_some(), "{server}");
    }
}

#[test]
fn token_and_server_save_acknowledgements_precede_any_network_request() {
    let mut runner = loaded();
    let commands = enter_token(&mut runner, "https://second.example/library/");
    no_spawn(&commands);
    assert!(commands.iter().any(
        |c| matches!(c, Command::Device(DeviceRequest::TypeText { save_as: Some(target), .. })
        if target.name == "readeck" && target.server.as_deref() == Some("https://second.example/library"))
    ));
    assert!(!commands
        .iter()
        .any(|c| matches!(c, Command::Store(StoreRequest::Save { .. }))));
    let commands = saved(&mut runner);
    no_spawn(&commands);
    assert!(commands.iter().any(
        |c| matches!(c, Command::Store(StoreRequest::Save { key, value })
        if key == SERVER && value == b"https://second.example/library")
    ));
    assert_eq!(runner.app_mut().server.as_deref(), Some(ORIGIN));
    let commands = runner.store_result(StoreResult::Saved { key: SERVER.into() });
    assert!(
        matches!(spawned(&commands).1, Task::Fetch { url, .. } if url.starts_with("https://second.example/library/api/"))
    );
    assert_eq!(
        runner.app_mut().server.as_deref(),
        Some("https://second.example/library")
    );
}
#[test]
fn failed_server_save_does_not_claim_connection_and_can_retry() {
    let mut runner = loaded();
    enter_token(&mut runner, "https://second.example");
    saved(&mut runner);
    let commands = runner.store_result(StoreResult::Denied(StoreError::Unwritable));
    no_spawn(&commands);
    assert!(runner.app_mut().pending_server.is_some());
    runner.action(action_id("dismiss"));
    let commands = runner.action(action_id("save-server"));
    assert!(commands
        .iter()
        .any(|c| matches!(c, Command::Store(StoreRequest::Save { key, .. }) if key == SERVER)));
    let commands = runner.store_result(StoreResult::Saved { key: SERVER.into() });
    assert!(
        matches!(spawned(&commands).1, Task::Fetch { url, .. } if url.starts_with("https://second.example/"))
    );
}
#[test]
fn saved_token_address_failure_never_claims_token_was_saved() {
    let mut runner = loaded();
    runner.action(action_id("settings"));
    runner.app_mut().draft = "https://second.example".into();
    runner.action(action_id("saved-token"));
    let commands = runner.store_result(StoreResult::Denied(StoreError::Unwritable));
    no_spawn(&commands);
    assert_eq!(
        runner.app_mut().problem.as_deref(),
        Some("The server address could not be saved. Continue to retry.")
    );
    assert_eq!(runner.app_mut().server.as_deref(), Some(ORIGIN));
    runner.action(action_id("dismiss"));
    let commands = runner.action(action_id("save-server"));
    assert!(commands
        .iter()
        .any(|c| matches!(c, Command::Store(StoreRequest::Save { key, .. }) if key == SERVER)));
    let commands = runner.store_result(StoreResult::Saved { key: SERVER.into() });
    assert!(
        matches!(spawned(&commands).1, Task::Fetch { url, .. } if url.starts_with("https://second.example/"))
    );
}

#[test]
fn server_validation_rejects_ambiguous_or_untrusted_addresses() {
    for server in ["https://read.example", "https://read.example:8443/library"] {
        assert!(valid_server(server));
    }
    for server in [
        "http://read.example",
        "https:///path",
        "https://:443/path",
        "https://read.example:bad/path",
        "https://a@read.example",
        "https://read.example?a=b",
        "https://read.example/#x",
        "https://read.example/../admin",
        "https://read.example/%2e%2e/admin",
        "https://read.example/\\admin",
    ] {
        assert!(!valid_server(server), "{server}");
    }
}
#[test]
fn restarts_load_address_but_never_load_a_token_from_app_state() {
    let (runner, commands) = configured();
    assert!(
        matches!(spawned(&commands).1, Task::Fetch { url, credential: Some(c), .. }
        if url == &format!("{ORIGIN}{LIST_PATH}") && c.secret == "readeck")
    );
    drop(runner);
}
#[test]
fn whole_library_search_encodes_query_and_counts_unreadable_entries() {
    let mut runner = loaded();
    let commands = search(&mut runner, " café & / ");
    assert!(matches!(spawned(&commands).1, Task::Fetch { url, .. }
        if url.ends_with("offset=0&sort=-created&search=caf%C3%A9%20%26%20%2F")));
    runner.task_outcome(
        spawned(&commands).0,
        TaskOutcome::Completed(batch(50, false)),
    );
    let commands = runner.action(action_id("next"));
    assert!(matches!(spawned(&commands).1, Task::Fetch { url, .. } if url.contains("offset=50")));
    runner.task_outcome(spawned(&commands).0, TaskOutcome::Completed(batch(1, true)));
    assert_eq!(runner.app_mut().search.as_ref().unwrap().offset, 50);
    let commands = runner.action(action_id("previous"));
    assert!(matches!(spawned(&commands).1, Task::Fetch { url, .. } if url.contains("offset=0")));
}
#[test]
fn cancelled_search_cannot_overwrite_restored_inbox() {
    let mut runner = loaded();
    let commands = search(&mut runner, "hello");
    let task = spawned(&commands).0;
    runner.action(ActionId::BACK);
    runner.task_outcome(task, TaskOutcome::Completed(batch(10, true)));
    assert_eq!(runner.app_mut().bookmarks.len(), 3);
    assert!(runner.app_mut().search.is_none());
}
#[test]
fn malformed_next_batch_preserves_results_and_offset() {
    let mut runner = loaded();
    let commands = search(&mut runner, "hello");
    runner.task_outcome(
        spawned(&commands).0,
        TaskOutcome::Completed(batch(50, true)),
    );
    let mut commands = Vec::new();
    for _ in 0..100 {
        commands = runner.action(action_id("next"));
        if commands.iter().any(|c| matches!(c, Command::Spawn { .. })) {
            break;
        }
    }
    runner.task_outcome(
        spawned(&commands).0,
        TaskOutcome::Completed(b"not json".to_vec()),
    );
    assert_eq!(runner.app_mut().bookmarks.len(), 50);
    assert_eq!(runner.app_mut().search.as_ref().unwrap().offset, 0);
    assert!(runner.app_mut().problem.is_some());
}
#[test]
fn mutations_wait_for_server_and_failures_keep_the_article() {
    let mut runner = loaded();
    read(&mut runner);
    runner.action(action_id(kobo_read::action::CONTROLS));
    let commands = runner.action(action_id("archive"));
    let (task, work) = spawned(&commands);
    assert!(
        matches!(work, Task::Update { method: UpdateMethod::Patch, body, .. } if body == r#"{"is_archived":true}"#)
    );
    assert_eq!(runner.app_mut().bookmarks.len(), 3);
    no_spawn(&runner.action(action_id("mark-read")));
    runner.task_outcome(task, TaskOutcome::Failed(TaskError::Unauthorized));
    assert_eq!(runner.app_mut().bookmarks.len(), 3);
    runner.action(action_id("dismiss"));
    let commands = runner.action(action_id("archive"));
    runner.task_outcome(spawned(&commands).0, TaskOutcome::Completed(Vec::new()));
    assert_eq!(runner.app_mut().bookmarks.len(), 2);
    assert_eq!(runner.app_mut().view, View::Inbox);
}
#[test]
fn deletion_requires_confirmation_and_favorite_is_independent_of_inbox_membership() {
    let mut runner = loaded();
    read(&mut runner);
    runner.action(action_id(kobo_read::action::CONTROLS));
    let commands = runner.action(action_id("favorite"));
    assert!(!runner.app_mut().bookmarks[0].marked);
    runner.task_outcome(spawned(&commands).0, TaskOutcome::Completed(Vec::new()));
    assert!(runner.app_mut().bookmarks[0].marked);
    assert_eq!(runner.app_mut().bookmarks.len(), 3);
    runner.action(action_id(kobo_read::action::CONTROLS));
    no_spawn(&runner.action(action_id("delete")));
    no_spawn(&runner.action(action_id("keep-article")));
    runner.action(action_id("delete"));
    let commands = runner.action(action_id("confirm-delete"));
    runner.task_outcome(spawned(&commands).0, TaskOutcome::Completed(Vec::new()));
    assert_eq!(runner.app_mut().bookmarks.len(), 2);
}
#[test]
fn reader_has_app_controls_and_no_unsynced_local_hold_action() {
    let mut runner = loaded();
    let commands = read(&mut runner);
    assert!(last_screen(&commands).hold.is_none());
    let commands = runner.action(action_id(kobo_read::action::CONTROLS));
    assert_eq!(key(last_screen(&commands), "Archive"), action_id("archive"));
    runner.action(ActionId::BACK);
    assert_eq!(runner.app_mut().view, View::Reading);
    runner.action(ActionId::BACK);
    assert_eq!(runner.app_mut().view, View::Inbox);
}
#[test]
fn reading_position_is_saved_and_scoped_to_exact_server_and_case_sensitive_id() {
    let mut runner = loaded();
    read(&mut runner);
    let commands = runner.action(action_id(kobo_read::action::FORWARD));
    let saved = commands
        .iter()
        .find_map(|c| match c {
            Command::Store(StoreRequest::Save { key, value }) if key.starts_with("p.") => {
                Some(value.clone())
            }
            _ => None,
        })
        .expect("saved position");
    let memory = decode_place(ORIGIN, &saved).unwrap();
    assert_eq!(memory, runner.app_mut().book.memory().unwrap().clone());
    assert!(decode_place("https://other.example", &saved).is_none());
    assert_ne!(place_key(ORIGIN, ID), place_key(ORIGIN, &ID.to_lowercase()));
    assert_ne!(
        place_key(ORIGIN, ID),
        place_key("https://other.example", ID)
    );
}
#[test]
fn saved_position_and_reading_size_are_restored_after_restart() {
    let mut runner = loaded();
    read(&mut runner);
    runner.action(action_id(kobo_read::action::FORWARD));
    runner.action(action_id(kobo_read::action::LARGER));
    let memory = runner.app_mut().book.memory().unwrap().clone();
    let id = runner.app_mut().open.clone().unwrap();
    let bytes = encode_place(ORIGIN, &memory);
    let (mut restarted, commands) = configured();
    restarted.app_mut().scale = memory.scale;
    fail(&mut restarted, spawned(&commands).0, TaskError::Offline);
    restarted.app_mut().bookmarks = parse_bookmarks(&batch(3, true)).unwrap().0;
    restarted.action(action_id("article-0"));
    restarted.store_result(StoreResult::Loaded {
        key: place_key(ORIGIN, &id),
        value: Some(bytes),
    });
    // Offline after the restart: the kept copy opens at the saved place.
    let commands = restarted.store_result(StoreResult::Loaded {
        key: kobo_sdk::cache_key(kept_key(ORIGIN, &id)),
        value: Some(encode_kept(
            ORIGIN,
            &id,
            format!(
                "<article>{}</article>",
                "<p>A paragraph for a long readable article, with words to wrap across lines.</p>"
                    .repeat(100)
            )
            .as_bytes(),
        )),
    });
    no_spawn(&commands);
    assert_eq!(restarted.app_mut().view, View::Reading);
    assert_eq!(restarted.app_mut().book.memory().unwrap(), &memory);
    for id in ["a".repeat(18), "Z".repeat(22)] {
        assert!(kobo_protocol::is_valid_key(&place_key(ORIGIN, &id)));
    }
}

/// Gets a code onto the screen and has it approved on the phone.
fn approve(runner: &mut AppRunner<Readeck>, commands: &[Command]) -> Vec<Command> {
    let mut answer = |commands: &[Command], body: &str| {
        let task = spawned(commands).0;
        runner.task_outcome(task, TaskOutcome::Completed(body.as_bytes().to_vec()))
    };
    let commands = answer(commands, r#"{"client_id":"urn:uuid:1"}"#);
    let commands = answer(
        &commands,
        r#"{"device_code":"d","user_code":"QWZRRVRK","verification_uri":"https://second.example/device","verification_uri_complete":"https://second.example/device?user_code=QWZRRVRK","expires_in":300,"interval":5}"#,
    );
    let shown = last_screen(&commands);
    assert!(
        shown.nodes.iter().any(|node| matches!(
            node,
            Node::Code { payload, .. } if payload == "https://second.example/device?user_code=QWZRRVRK"
        )),
        "{shown:?}"
    );
    let commands = answer(&commands, "");
    answer(&commands, r#"{"access_token":"a-key"}"#)
}

#[test]
fn a_code_approved_on_a_phone_connects_without_typing_a_token() {
    let mut runner = loaded();
    runner.action(action_id("settings"));
    runner.action(action_id("server-address"));
    let commands = runner.type_text("https://second.example");
    let commands = approve(&mut runner, &commands);
    no_spawn(&commands);
    assert!(commands.iter().any(|c| matches!(
        c,
        Command::Device(DeviceRequest::SetServerSecret { name, server, value })
            if name == "readeck" && server == "https://second.example" && value.as_str() == "a-key"
    )));
    assert!(!commands
        .iter()
        .any(|c| matches!(c, Command::Store(StoreRequest::Save { .. }))));
    let commands = runner.device_result(DeviceResult::Done);
    assert!(commands.iter().any(|c| matches!(
        c,
        Command::Store(StoreRequest::Save { key, value })
            if key == SERVER && value == b"https://second.example"
    )));
    let commands = runner.store_result(StoreResult::Saved { key: SERVER.into() });
    assert!(
        matches!(spawned(&commands).1, Task::Fetch { url, .. } if url.starts_with("https://second.example/api/"))
    );
}

#[test]
fn a_sign_in_the_reader_cannot_keep_says_so_and_changes_nothing() {
    let mut runner = loaded();
    runner.action(action_id("settings"));
    runner.action(action_id("server-address"));
    let commands = runner.type_text("https://second.example");
    approve(&mut runner, &commands);
    let commands = runner.device_result(DeviceResult::Failed(kobo_sdk::DeviceError::Backend));
    no_spawn(&commands);
    assert!(format!("{:?}", last_screen(&commands)).contains("could not be saved"));
    assert_eq!(runner.app_mut().server.as_deref(), Some(ORIGIN));
    runner.action(action_id("dismiss"));
    assert!(runner.app_mut().pending_server.is_none());
}

#[test]
fn rejected_token_does_not_save_address_or_fetch() {
    let mut runner = loaded();
    enter_token(&mut runner, "https://second.example");
    let commands = runner.answer_text(kobo_sdk::TextOutcome::Denied(
        kobo_sdk::DenyReason::PolicyRejected,
    ));
    no_spawn(&commands);
    assert!(!commands
        .iter()
        .any(|c| matches!(c, Command::Store(StoreRequest::Save { .. }))));
    assert!(runner.app_mut().account.is_open());
    assert_eq!(runner.app_mut().server.as_deref(), Some(ORIGIN));
}

#[test]
fn failed_position_load_never_fetches_or_overwrites_the_saved_position() {
    let mut runner = loaded();
    runner.action(action_id("article-0"));
    let commands = runner.store_result(StoreResult::Denied(StoreError::Unwritable));
    no_spawn(&commands);
    assert!(!commands
        .iter()
        .any(|c| matches!(c, Command::Store(StoreRequest::Save { .. }))));
    assert!(runner.app_mut().problem.is_some());
}

#[test]
fn ordinary_images_fetch_without_token_and_other_origins_are_not_requested() {
    let mut runner = loaded();
    runner.action(action_id("article-0"));
    let id = runner.app_mut().open.clone().unwrap();
    runner.store_result(StoreResult::Loaded {
        key: place_key(ORIGIN, &id),
        value: None,
    });
    let commands = runner.store_result(StoreResult::Loaded {
        key: kobo_sdk::cache_key(kept_key(ORIGIN, &id)),
        value: None,
    });
    let commands = runner.task_outcome(spawned(&commands).0, TaskOutcome::Completed(
        br#"<p>An illustration.</p><img src="/pictures/one.png"/><img src="https://other.example/two.png"/>"#.to_vec()));
    let (_, work) = spawned(&commands);
    assert!(
        matches!(work, Task::Fetch { url, credential: None, .. } if url == "https://read.example/pictures/one.png")
    );
    assert!(!commands.iter().any(|c| matches!(c, Command::Spawn { work: Task::Fetch { url, .. }, .. } if url.contains("other.example"))));
}
#[test]
fn article_actions_fit_at_each_interface_size() {
    let screen = Readeck::default().controls();
    for scale in TextScale::STEPS {
        let panel = kobo_sdk::DisplayMetrics::for_panel(1072, 1448, 300, scale);
        let result = screen.diagnostics(&panel, &kobo_sdk::Chrome::measuring(true));
        assert!(!result.has_errors(), "{scale:?}: {:?}", result.issues);
        for action in [
            "mark-read",
            "favorite",
            "archive",
            "delete",
            "return-article",
        ] {
            assert!(
                result.layout.rect_of_action(action_id(action)).is_some(),
                "{action}"
            );
        }
    }
}

#[test]
fn screens_fit_clara_and_elipsa() {
    use kobo_sdk::{Chrome, DiagnosticSeverity, DisplayMetrics};
    for metrics in [
        CLARA_BW_METRICS,
        DisplayMetrics {
            width: 1404,
            height: 1872,
            pixels_per_inch: 227,
            ..CLARA_BW_METRICS
        },
    ] {
        let mut runner = AppRunner::with_metrics(Readeck::default(), metrics);
        runner.start();
        let commands = runner.store_result(StoreResult::Loaded {
            key: SERVER.into(),
            value: Some(ORIGIN.as_bytes().to_vec()),
        });
        runner.store_result(StoreResult::Loaded {
            key: SCALE.into(),
            value: None,
        });
        runner.store_result(StoreResult::Loaded {
            key: kobo_sdk::cache_key(inbox_key(ORIGIN)),
            value: None,
        });
        let commands = runner.task_outcome(
            spawned(&commands).0,
            TaskOutcome::Completed(batch(50, true)),
        );
        runner.store_result(StoreResult::Saved {
            key: kobo_sdk::cache_key(inbox_key(ORIGIN)),
        });
        let mut screens = vec![last_screen(&commands).clone()];
        let refresh = runner.action(action_id("refresh"));
        let refused = runner.task_outcome(
            spawned(&refresh).0,
            TaskOutcome::Failed(TaskError::Unauthorized),
        );
        screens.push(last_screen(&refused).clone());
        let refresh = runner.action(action_id("refresh"));
        runner.task_outcome(spawned(&refresh).0, TaskOutcome::Completed(batch(50, true)));
        runner.store_result(StoreResult::Saved {
            key: kobo_sdk::cache_key(inbox_key(ORIGIN)),
        });
        screens.push(last_screen(&read(&mut runner)).clone());
        screens.push(last_screen(&runner.action(action_id(kobo_read::action::CONTROLS))).clone());
        runner.action(ActionId::BACK);
        runner.action(ActionId::BACK);
        screens.push(last_screen(&runner.action(action_id("settings"))).clone());
        for screen in screens {
            // With the chrome the runtime draws it with: a reading screen has
            // no status band, and its bar, when called back, is drawn over it.
            let chrome = Chrome::for_screen(&screen, false, Chrome::measuring(false).status);
            let errors: Vec<_> = screen
                .diagnostics(&metrics, &chrome)
                .issues
                .into_iter()
                .filter(|i| i.severity == DiagnosticSeverity::Error)
                .collect();
            assert!(errors.is_empty(), "layout: {errors:?}");
        }
    }
}

#[test]
fn a_failed_refresh_shows_its_cause_over_the_kept_inbox_and_never_an_empty_one() {
    let (mut runner, commands) = configured();
    let list = spawned(&commands).0;
    runner.app_mut().bookmarks = parse_bookmarks(&batch(3, true)).unwrap().0;
    let commands = runner.task_outcome(list, TaskOutcome::Failed(TaskError::Unauthorized));
    let drawn = format!("{:?}", last_screen(&commands));
    assert!(drawn.contains("Article 0"), "the kept inbox stays: {drawn}");
    assert!(drawn.contains("did not accept your account"), "{drawn}");
    assert!(drawn.contains("kobo connect readeck"), "{drawn}");
    assert!(drawn.contains("Sign in again"), "{drawn}");
    assert!(!drawn.contains("inbox is empty"), "{drawn}");
    assert!(
        last_screen(&commands).nodes.iter().any(|node| matches!(
            node,
            Node::Banner { level: BannerLevel::Error, action: Some(action), .. }
                if action.action == action_id("sign-in-again")
        )),
        "the refused account's banner carries the way to sign in again: {drawn}"
    );
    assert!(
        !drawn.contains("label: \"Search\""),
        "search would spend the same refused account: {drawn}"
    );
    let commands = runner.action(action_id("sign-in-again"));
    let prompt = format!("{:?}", last_screen(&commands));
    assert!(prompt.contains("Asking Readeck for a code"), "{prompt}");
    assert!(
        !prompt.contains("Step 2 of 3") && !prompt.contains("Steps {"),
        "signing in again is the sign-in alone, not the connect flow: {prompt}"
    );

    let (mut empty, commands) = configured();
    let commands = fail(&mut empty, spawned(&commands).0, TaskError::Offline);
    let drawn = format!("{:?}", last_screen(&commands));
    assert!(drawn.contains("Join Wi-Fi"), "{drawn}");
    assert!(!drawn.contains("inbox is empty"), "{drawn}");
}

#[test]
fn an_inbox_kept_from_the_last_visit_is_shown_when_the_refresh_fails() {
    let mut runner = AppRunner::new(Readeck::default());
    runner.start();
    let commands = runner.store_result(StoreResult::Loaded {
        key: SERVER.into(),
        value: Some(ORIGIN.as_bytes().to_vec()),
    });
    let list = spawned(&commands).0;
    runner.store_result(StoreResult::Loaded {
        key: SCALE.into(),
        value: None,
    });
    runner.store_result(StoreResult::Loaded {
        key: kobo_sdk::cache_key(inbox_key(ORIGIN)),
        value: Some(batch(2, true)),
    });
    let commands = fail(&mut runner, list, TaskError::Unreachable);
    let drawn = format!("{:?}", last_screen(&commands));
    assert!(drawn.contains("Article 1"), "{drawn}");
    assert!(drawn.contains("did not answer"), "{drawn}");
}

#[test]
fn a_server_written_from_the_computer_is_picked_up_on_return_without_a_restart() {
    let mut runner = AppRunner::new(Readeck::default());
    runner.start();
    runner.store_result(StoreResult::Loaded {
        key: SERVER.into(),
        value: None,
    });
    runner.store_result(StoreResult::Loaded {
        key: SCALE.into(),
        value: None,
    });
    assert_eq!(runner.app_mut().view, View::Server);
    let commands = runner.action(action_id("check-again"));
    assert!(commands
        .iter()
        .any(|c| matches!(c, Command::Store(StoreRequest::Load { key }) if key == SERVER)));
    let commands = runner.store_result(StoreResult::Loaded {
        key: SERVER.into(),
        value: None,
    });
    assert!(format!("{:?}", last_screen(&commands)).contains("No server has arrived"));

    runner.lifecycle(kobo_sdk::Lifecycle::Foreground);
    let commands = runner.store_result(StoreResult::Loaded {
        key: SERVER.into(),
        value: Some(ORIGIN.as_bytes().to_vec()),
    });
    assert_eq!(runner.app_mut().server.as_deref(), Some(ORIGIN));
    assert_eq!(runner.app_mut().view, View::Inbox);
    let _ = spawned(&commands);
}

#[test]
fn connecting_names_its_three_steps_and_offers_the_token_page_on_the_owners_server() {
    let mut runner = loaded();
    let commands = runner.action(action_id("settings"));
    let server = last_screen(&commands);
    let field = server.nodes.iter().find_map(|node| match node {
        Node::Field {
            action,
            label,
            kind,
            value,
            ..
        } => Some((*action, label.clone(), *kind, value.clone())),
        _ => None,
    });
    assert_eq!(
        field,
        Some((
            action_id("server-address"),
            Some("Server address".to_owned()),
            FieldKind::Address,
            ORIGIN.to_owned()
        )),
        "{server:?}"
    );
    assert!(
        server.nodes.iter().any(|node| matches!(
            node,
            Node::Steps {
                current: 0,
                total: 3,
                ..
            }
        )),
        "{server:?}"
    );
    let commands = runner.action(action_id("server-address"));
    assert!(
        commands.iter().any(|c| matches!(
            c,
            Command::Device(DeviceRequest::TypeText { kind: FieldKind::Address, initial, submit, .. })
                if initial == ORIGIN && submit == "Next"
        )),
        "the address opens on the address keys with the current server in it"
    );
    let commands = runner.type_text("https://second.example/library/");
    let asking = last_screen(&commands);
    assert!(
        asking.nodes.iter().any(|node| matches!(
            node,
            Node::Steps {
                current: 1,
                total: 3,
                ..
            }
        )),
        "{asking:?}"
    );
    let task = spawned(&commands).0;
    let commands = fail(&mut runner, task, TaskError::NotFound);
    let prompt = last_screen(&commands);
    assert!(
        prompt.nodes.iter().any(|node| matches!(
            node,
            Node::Steps {
                current: 1,
                total: 3,
                ..
            }
        )),
        "{prompt:?}"
    );
    let commands = runner.action(action_id("credential.phone"));
    assert!(
        last_screen(&commands).nodes.iter().any(|node| matches!(
            node,
            Node::Code { payload, .. } if payload == "https://second.example/library/profile/tokens"
        )),
        "{:?}",
        last_screen(&commands)
    );
}

#[test]
fn a_refused_address_is_said_under_the_field_and_kept_to_mend() {
    let mut runner = loaded();
    runner.action(action_id("settings"));
    runner.action(action_id("server-address"));
    let commands = runner.type_text("http://read.example");
    let screen = last_screen(&commands);
    assert!(
        screen.nodes.iter().any(|node| matches!(
            node,
            Node::Field { value, error: Some(error), .. }
                if value == "http://read.example" && error.contains("https://")
        )),
        "{screen:?}"
    );
    assert!(runner.app_mut().problem.is_none());
    assert!(!runner.app_mut().account.is_open());
}

#[test]
fn backing_out_of_a_search_returns_to_the_inbox() {
    let mut runner = loaded();
    runner.action(action_id("search"));
    let commands = runner.cancel_text();
    no_spawn(&commands);
    assert_eq!(runner.app_mut().view, View::Inbox);
    assert!(runner.app_mut().search.is_none());
}

/// The first connect step reads in the order every connect screen does: a
/// banner first, then the command, then Check again directly under it. Once
/// a check has found nothing, Check again is the action of the banner that
/// says so, and nowhere else; it is never in the top bar. Every size, held
/// either way, keeps the command, Check again, the field and Use saved token
/// on the panel.
#[test]
fn the_connect_step_puts_check_again_under_the_command_then_on_the_banner_at_every_size() {
    use kobo_sdk::{Chrome, DisplayMetrics, Orientation};
    use kobo_ui::TextScale;
    for text_scale in TextScale::STEPS {
        for orientation in [Orientation::Portrait, Orientation::Landscape] {
            let metrics = DisplayMetrics {
                text_scale,
                ..CLARA_BW_METRICS
            }
            .oriented(orientation);
            let runner = AppRunner::with_metrics(Readeck::default(), metrics);
            for (checked, refused) in [(false, false), (true, false), (true, true)] {
                let app = Readeck {
                    view: View::Server,
                    server_check: if checked {
                        ServerCheck::FoundNothing
                    } else {
                        ServerCheck::Unchecked
                    },
                    draft: if refused {
                        "http://read.example".to_owned()
                    } else {
                        String::new()
                    },
                    address_error: refused.then(|| "Use an https address.".to_owned()),
                    ..Readeck::default()
                };
                let at =
                    format!("{text_scale:?} {orientation:?} checked {checked} refused {refused}");
                let screen = app.server_screen(&runner.context());
                let diagnostics = screen.diagnostics(&metrics, &Chrome::measuring(true));
                assert!(
                    diagnostics.issues.is_empty(),
                    "{at}: {:?}",
                    diagnostics.issues
                );
                for action in ["check-again", "server-address", "saved-token"] {
                    assert!(
                        diagnostics
                            .layout
                            .rect_of_action(action_id(action))
                            .is_some(),
                        "{at}: {action}"
                    );
                }
                let offered = diagnostics
                    .layout
                    .nodes
                    .iter()
                    .filter(|node| node.kind.acts_on() == Some(action_id("check-again")))
                    .count();
                assert_eq!(offered, 1, "{at}");
                assert!(
                    screen
                        .top_bar
                        .as_ref()
                        .is_none_or(|bar| bar.actions.is_empty()),
                    "{at}"
                );
                let command = screen
                    .nodes
                    .iter()
                    .position(|node| format!("{node:?}").contains("kobo connect readeck"))
                    .unwrap_or_else(|| panic!("{at}: no command"));
                let on_banner = matches!(
                    screen.nodes.first(),
                    Some(Node::Banner { action: Some(action), .. })
                        if action.action == action_id("check-again")
                );
                assert_eq!(on_banner, checked, "{at}");
                if !checked {
                    assert!(
                        matches!(
                            screen.nodes.get(command + 1),
                            Some(Node::Button { action, .. }) if *action == action_id("check-again")
                        ),
                        "{at}: Check again is not directly under the command"
                    );
                }
                if refused {
                    assert!(
                        format!("{screen:?}").contains("Use an https address."),
                        "{at}"
                    );
                }
            }
        }
    }
}

/// A check that finds no server says so on a banner over the connect step,
/// rather than on a screen of its own the owner has to dismiss before trying
/// again.
#[test]
fn a_check_that_finds_no_server_keeps_the_connect_step_under_its_banner() {
    let mut runner = AppRunner::new(Readeck::default());
    runner.start();
    runner.store_result(StoreResult::Loaded {
        key: SERVER.into(),
        value: None,
    });
    runner.store_result(StoreResult::Loaded {
        key: SCALE.into(),
        value: None,
    });
    runner.action(action_id("check-again"));
    let commands = runner.store_result(StoreResult::Loaded {
        key: SERVER.into(),
        value: None,
    });
    let screen = last_screen(&commands);
    assert!(runner.app_mut().problem.is_none());
    assert!(
        matches!(
            screen.nodes.first(),
            Some(Node::Banner { text, action: Some(action), .. })
                if text == NO_SERVER_YET && action.action == action_id("check-again")
        ),
        "{screen:?}"
    );
    assert!(screen.nodes.iter().any(|node| matches!(
        node,
        Node::Field { action, .. } if *action == action_id("server-address")
    )));
}

#[test]
fn an_article_with_a_usual_twenty_two_character_id_is_kept_under_a_key_the_store_accepts() {
    let id = "Xl0gqn8v1PZqZrmkt4AbCd";
    let key = kobo_sdk::cache_key(kept_key(ORIGIN, id));
    assert!(kobo_protocol::is_valid_key(&key), "{key}");
    assert_ne!(kept_key(ORIGIN, id), kept_key(ORIGIN, &id.to_lowercase()));
    let kept = encode_kept(ORIGIN, id, b"<p>Kept</p>");
    assert_eq!(decode_kept(ORIGIN, id, &kept), Some("<p>Kept</p>"));
    assert_eq!(
        decode_kept(ORIGIN, &id.to_lowercase(), &kept),
        None,
        "a copy kept for another id never opens as this one"
    );
    assert_eq!(decode_kept("https://other.example", id, &kept), None);
}

#[test]
fn an_article_the_store_refuses_to_keep_says_so_in_the_reader() {
    let mut runner = loaded();
    runner.action(action_id("article-0"));
    let id = runner.app_mut().open.clone().unwrap();
    runner.store_result(StoreResult::Loaded {
        key: place_key(ORIGIN, &id),
        value: None,
    });
    let commands = runner.store_result(StoreResult::Loaded {
        key: kobo_sdk::cache_key(kept_key(ORIGIN, &id)),
        value: None,
    });
    let commands = runner.task_outcome(
        spawned(&commands).0,
        TaskOutcome::Completed(b"<article><p>A short article.</p></article>".to_vec()),
    );
    assert!(commands.iter().any(|c| matches!(
        c,
        Command::Store(StoreRequest::Save { key, .. })
            if *key == kobo_sdk::cache_key(kept_key(ORIGIN, &id))
    )));
    let commands = runner.store_result(StoreResult::Denied(StoreError::TooFull));
    let drawn = format!("{:?}", last_screen(&commands));
    assert!(drawn.contains("could not be kept on the reader"), "{drawn}");
    assert_eq!(runner.app_mut().view, View::Reading);
}

#[test]
fn the_inbox_says_which_page_of_how_many_it_is_on() {
    let (mut runner, commands) = configured();
    let commands = runner.task_outcome(
        spawned(&commands).0,
        TaskOutcome::Completed(batch(30, true)),
    );
    let turns = last_screen(&commands).page_turns.expect("page turns");
    assert!(
        matches!(turns.position, Some((1, of)) if of > 1),
        "{turns:?}"
    );
}

#[test]
fn a_refresh_keeps_the_inbox_on_screen_and_the_owner_can_still_open_an_article() {
    let mut runner = loaded();
    let commands = runner.action(action_id("refresh"));
    let (list, _) = spawned(&commands);
    let drawn = format!("{:?}", last_screen(&commands));
    assert!(drawn.contains("Article 0"), "{drawn}");
    assert!(
        drawn.contains("Checking Readeck for new articles."),
        "{drawn}"
    );
    assert!(!drawn.contains("Loading articles"), "{drawn}");
    // A second Refresh while one runs does not start another.
    runner.action(action_id("more"));
    no_spawn(&runner.action(action_id("refresh")));
    let commands = fail(&mut runner, list, TaskError::Unreachable);
    let drawn = format!("{:?}", last_screen(&commands));
    assert!(!drawn.contains("Checking Readeck"), "{drawn}");
    assert!(drawn.contains("did not answer"), "{drawn}");
    assert!(drawn.contains("Article 0"), "{drawn}");

    let mut runner = loaded();
    runner.action(action_id("refresh"));
    runner.action(action_id("article-1"));
    assert_eq!(
        runner.app_mut().open.as_deref(),
        Some(&*format!("{:018}", 1))
    );
}

#[test]
fn the_article_controls_offer_type_size_and_light_beside_the_changes() {
    let mut runner = loaded();
    read(&mut runner);
    let commands = runner.action(action_id(kobo_read::action::CONTROLS));
    let steppers: Vec<_> = last_screen(&commands)
        .nodes
        .iter()
        .filter_map(|node| match node {
            Node::Stepper {
                label, less, more, ..
            } => Some((label.clone(), less.action, more.action)),
            _ => None,
        })
        .collect();
    assert_eq!(steppers.len(), 2, "{steppers:?}");
    assert!(steppers[0].0.starts_with("Type size "), "{steppers:?}");
    assert_eq!(steppers[0].2, action_id(kobo_read::action::LARGER));
    assert_eq!(steppers[1].1, action_id(kobo_read::action::DIMMER));
    let before = runner.app_mut().book.memory().unwrap().scale;
    runner.action(action_id(kobo_read::action::LARGER));
    assert_ne!(runner.app_mut().book.memory().unwrap().scale, before);
    assert_eq!(runner.app_mut().view, View::Controls);
}

#[test]
fn an_address_typed_without_its_scheme_is_taken_as_https() {
    assert_eq!(
        typed_server(" read.example/ "),
        Ok("https://read.example".to_owned())
    );
    assert_eq!(
        typed_server("http://read.example"),
        Err("Readeck needs an address that starts with https://, or http:// for a server at home.")
    );
    assert!(typed_server("https://").is_err());
    // The full address typed after a scheme already in the field is still
    // the one server, not https://https://.
    assert_eq!(
        typed_server("https://https://read.example"),
        Ok("https://read.example".to_owned())
    );
}
