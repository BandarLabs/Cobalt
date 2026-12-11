use super::*;
use kobo_sdk::{AppRunner, Command, StoreError, StoreRequest, TaskError};

const ORIGIN: &str = "https://read.example";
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
fn no_spawn(commands: &[Command]) {
    assert!(!commands.iter().any(|c| matches!(c, Command::Spawn { .. })));
}
fn batch(count: usize, readable: bool) -> Vec<u8> {
    let readable = if readable {
        "archives/1/1_readability.json"
    } else {
        "unavailable"
    };
    format!(
        r#"{{"data":{{"links":[{}],"nextCursor":{}}},"success":true,"message":"Success"}}"#,
        (1..=count)
            .map(|i| format!(
                r#"{{"id":{i},"name":"Article {i}","url":"https://www.site{i}.example/a","readable":"{readable}","collection":{{"id":1,"name":"Reading"}},"tags":[],"pinnedBy":[]}}"#
            ))
            .collect::<Vec<_>>()
            .join(","),
        if count == 50 { "50" } else { "null" }
    )
    .into_bytes()
}
fn configured() -> (AppRunner<Linkwarden>, Vec<Command>) {
    let mut runner = AppRunner::new(Linkwarden::default());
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
fn loaded() -> AppRunner<Linkwarden> {
    let (mut runner, commands) = configured();
    runner.task_outcome(spawned(&commands).0, TaskOutcome::Completed(batch(3, true)));
    runner.store_result(StoreResult::Saved {
        key: kobo_sdk::cache_key(inbox_key(ORIGIN)),
    });
    runner
}
fn read(runner: &mut AppRunner<Linkwarden>) -> Vec<Command> {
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
        matches!(work, Task::Fetch { credential: Some(c), .. } if c == &Credential::bearer("linkwarden"))
    );
    let mut commands = runner.task_outcome(
        task,
        TaskOutcome::Completed(
            format!(
                r#"{{"title":"Article","content":"<article>{}</article>"}}"#,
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
fn search(runner: &mut AppRunner<Linkwarden>, query: &str) -> Vec<Command> {
    runner.action(action_id("search"));
    runner.type_text(query)
}
fn enter_token(runner: &mut AppRunner<Linkwarden>, origin: &str) -> Vec<Command> {
    runner.action(action_id("settings"));
    runner.action(action_id("server-address"));
    let commands = runner.type_text(origin);
    assert!(
        format!("{:?}", last_screen(&commands)).contains("Enter account key"),
        "a typed address goes straight on to the token"
    );
    // The token is typed on the runtime's keyboard and kept by the runtime.
    // Linkwarden says only where it goes.
    runner.action(action_id("credential.enter"))
}
/// The runtime's answer to the token field, and the check that reports the
/// token saved.
fn saved(runner: &mut AppRunner<Linkwarden>) -> Vec<Command> {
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
        matches!(spawned(&commands).1, Task::Fetch { url, credential: Some(c), .. } if url.starts_with("https://second.example/library/") && c == &Credential::bearer("linkwarden"))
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
        if target.name == "linkwarden" && target.server.as_deref() == Some("https://second.example/library"))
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
fn lists_only_links_with_a_readable_copy_and_names_site_and_collection() {
    let (bookmarks, next) = parse_bookmarks(&batch(3, true)).unwrap();
    assert_eq!(bookmarks.len(), 3);
    assert_eq!(next, None);
    assert_eq!(bookmarks[0].title, "Article 1");
    assert_eq!(bookmarks[0].summary, "site1.example · Reading");
    assert!(parse_bookmarks(&batch(3, false)).unwrap().0.is_empty());
    assert_eq!(parse_bookmarks(&batch(50, true)).unwrap().1, Some(50));
    assert_eq!(
        parse_bookmarks(br#"{"data":[],"success":true,"message":"Nothing found."}"#),
        Some((Vec::new(), None))
    );
    assert!(parse_bookmarks(b"not json").is_none());
}

#[test]
fn pinned_links_wear_the_bookmark_mark() {
    let reply = br#"{"data":{"links":[{"id":7,"name":"Pinned","url":"https://a.example","readable":"archives/1/7_readability.json","collection":{"name":"C"},"pinnedBy":[{"id":1}]}],"nextCursor":null}}"#;
    let (bookmarks, _) = parse_bookmarks(reply).unwrap();
    assert!(bookmarks[0].marked);
}

#[test]
fn readable_copy_is_its_content_field_only() {
    assert_eq!(
        readable_html(br#"{"title":"T","content":"<p>Hi</p>","textContent":"Hi"}"#).as_deref(),
        Some("<p>Hi</p>")
    );
    assert!(readable_html(br#"{"content":"  "}"#).is_none());
    assert!(readable_html(br#"{"title":"T"}"#).is_none());
    assert!(readable_html(b"<html>").is_none());
}

#[test]
fn search_paths_are_encoded_and_carry_the_cursor() {
    assert_eq!(
        search_path("a b&c", None),
        "/api/v1/search?sort=0&searchQueryString=a%20b%26c"
    );
    assert_eq!(
        search_path("x", Some(50)),
        "/api/v1/search?sort=0&cursor=50&searchQueryString=x"
    );
    assert_eq!(article_path("42"), "/api/v1/archives/42?format=3");
}

#[test]
fn search_pages_forward_and_back_through_cursors() {
    let mut runner = loaded();
    let commands = search(&mut runner, "rust");
    let (first, work) = spawned(&commands);
    assert!(
        matches!(work, Task::Fetch { url, .. } if url == &format!("{ORIGIN}/api/v1/search?sort=0&searchQueryString=rust"))
    );
    runner.task_outcome(first, TaskOutcome::Completed(batch(50, true)));
    assert_eq!(runner.app_mut().search.as_ref().unwrap().next, Some(50));
    let commands = runner.action(action_id("next"));
    let commands = if commands.iter().any(|c| matches!(c, Command::Spawn { .. })) {
        commands
    } else {
        // The first page of rows is turned before another batch is asked for.
        let mut last = Vec::new();
        for _ in 0..20 {
            last = runner.action(action_id("next"));
            if last.iter().any(|c| matches!(c, Command::Spawn { .. })) {
                break;
            }
        }
        last
    };
    let (second, work) = spawned(&commands);
    assert!(
        matches!(work, Task::Fetch { url, .. } if url.ends_with("&cursor=50&searchQueryString=rust"))
    );
    runner.task_outcome(second, TaskOutcome::Completed(batch(3, true)));
    let search = runner.app_mut().search.as_ref().unwrap();
    assert_eq!(search.cursor, Some(50));
    assert_eq!(search.history, vec![None]);
    assert_eq!(search.next, None);
}

#[test]
fn reader_offers_no_edits_to_the_library() {
    let mut runner = loaded();
    let commands = read(&mut runner);
    let controls = runner.action(action_id(kobo_read::action::CONTROLS));
    let text = format!("{:?}", last_screen(&controls));
    for edit in ["Delete", "Archive", "Mark read", "Favorite"] {
        assert!(!text.contains(edit), "{edit}");
    }
    let _ = commands;
}

#[test]
fn titles_lose_the_site_name_and_rows_show_collection_and_tags() {
    assert_eq!(
        without_site_name(
            "Tide - Simple English Wikipedia, the free encyclopedia",
            "simple.wikipedia.org"
        ),
        "Tide"
    );
    assert_eq!(
        without_site_name("Notes - Part 2", "example.com"),
        "Notes - Part 2"
    );
    let link = kobo_json::parse(
        r#"{"id": 4, "name": "Mars - Wikipedia", "url": "https://en.wikipedia.org/wiki/Mars",
        "readable": "archives/1/4_readability.json", "collection": {"name": "Unorganized"},
        "tags": [{"name": "space"}, {"name": "science"}, {"name": "extra"}]}"#,
    )
    .expect("json");
    let parsed = parse_bookmark(&link).expect("bookmark");
    assert_eq!(parsed.title, "Mars");
    assert_eq!(parsed.summary, "en.wikipedia.org · #space #science");
}

#[test]
fn a_second_search_clears_the_last_one_and_keeps_the_saved_inbox() {
    let mut runner = loaded();
    let (first, _) = {
        let commands = search(&mut runner, "rust");
        let (task, work) = spawned(&commands);
        (task, work.clone())
    };
    runner.task_outcome(first, TaskOutcome::Completed(batch(3, true)));
    assert_eq!(runner.app_mut().bookmarks.len(), 3);
    let commands = search(&mut runner, "go");
    assert!(
        runner.app_mut().bookmarks.is_empty(),
        "the last search's rows do not sit under the new query"
    );
    let (second, _) = spawned(&commands);
    // A failed request leaves nothing of the old query behind either.
    runner.task_outcome(second, TaskOutcome::Failed(TaskError::NoCredential));
    assert!(runner.app_mut().bookmarks.is_empty());
    assert_eq!(
        runner.app_mut().search.as_ref().unwrap().inbox.len(),
        3,
        "the inbox saved before searching is kept apart"
    );
}

#[test]
fn an_empty_newest_batch_points_to_search_not_an_empty_library() {
    let (mut runner, commands) = configured();
    let commands = runner.task_outcome(
        spawned(&commands).0,
        TaskOutcome::Completed(batch(3, false)),
    );
    let text = format!("{:?}", last_screen(&commands));
    assert!(text.contains("newest batch"), "{text}");
    assert!(text.contains("Search"), "{text}");
    assert!(!text.contains("library has no links"), "{text}");
}

#[test]
fn a_server_change_while_reading_saves_and_closes_the_reader() {
    let mut runner = loaded();
    read(&mut runner);
    assert_eq!(runner.app_mut().view, View::Reading);
    let id = runner.app_mut().open.clone().unwrap();
    let commands = runner.resume();
    assert!(commands
        .iter()
        .any(|c| matches!(c, Command::Store(StoreRequest::Load { key }) if key == SERVER)));
    let commands = runner.store_result(StoreResult::Loaded {
        key: SERVER.into(),
        value: Some(b"https://other.example".to_vec()),
    });
    assert!(
        commands.iter().any(|c| matches!(c, Command::Store(StoreRequest::Save { key, .. }) if *key == place_key(ORIGIN, &id))),
        "the position is saved under the old server"
    );
    let app = runner.app_mut();
    assert_eq!(app.open, None);
    assert_eq!(app.view, View::Inbox);
    assert_eq!(app.server.as_deref(), Some("https://other.example"));
}

#[test]
fn coming_back_after_a_failed_later_batch_retries_that_batch() {
    let mut runner = loaded();
    let commands = search(&mut runner, "rust");
    runner.task_outcome(
        spawned(&commands).0,
        TaskOutcome::Completed(batch(50, true)),
    );
    runner.app_mut().search.as_mut().unwrap().cursor = Some(50);
    let commands = runner.action(action_id("refresh"));
    runner.task_outcome(
        spawned(&commands).0,
        TaskOutcome::Failed(TaskError::NoCredential),
    );
    assert!(runner.app_mut().failure.is_some());
    runner.resume();
    let commands = runner.store_result(StoreResult::Loaded {
        key: SERVER.into(),
        value: Some(ORIGIN.as_bytes().to_vec()),
    });
    let (_, work) = spawned(&commands);
    assert!(
        matches!(work, Task::Fetch { url, .. } if url.contains("cursor=50")),
        "{work:?}"
    );
}

#[test]
fn a_replaced_token_on_the_same_server_leaves_the_connection_screen() {
    let mut runner = loaded();
    runner.action(action_id("settings"));
    runner.action(action_id("server-address"));
    assert_eq!(runner.app_mut().view, View::Server);
    let commands = runner.action(action_id("check-again"));
    assert!(commands
        .iter()
        .any(|c| matches!(c, Command::Store(StoreRequest::Load { key }) if key == SERVER)));
    let commands = runner.store_result(StoreResult::Loaded {
        key: SERVER.into(),
        value: Some(ORIGIN.as_bytes().to_vec()),
    });
    assert_eq!(runner.app_mut().view, View::Inbox);
    let (_, work) = spawned(&commands);
    assert!(matches!(work, Task::Fetch { .. }));
}
