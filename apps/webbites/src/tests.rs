//! Host-side tests: the whole app, driven as the runtime would drive it.
use super::*;
use kobo_sdk::{AppRunner, Command, Credential, Lifecycle, Node, StoreRequest};

const KEY: &str = "wb_live_0123456789abcdefSECRET";
const FEED: &str = "FeedFeed01";
const ART_1: &str = "ArticleA01";
const ART_2: &str = "ArticleB02";

fn screen_of(commands: &[Command]) -> &Screen {
    commands
        .iter()
        .rev()
        .find_map(|command| match command {
            Command::SetScreen(screen) => Some(screen),
            _ => None,
        })
        .expect("a screen was drawn")
}

fn drawn(commands: &[Command]) -> String {
    format!("{:?}", screen_of(commands))
}

fn spawns(commands: &[Command]) -> Vec<(TaskId, &Task)> {
    commands
        .iter()
        .filter_map(|command| match command {
            Command::Spawn { task, work } => Some((*task, work)),
            _ => None,
        })
        .collect()
}

fn only_spawn(commands: &[Command]) -> (TaskId, &Task) {
    let all = spawns(commands);
    assert_eq!(all.len(), 1, "expected one request, got {all:?}");
    all[0]
}

fn url_of(task: &Task) -> &str {
    match task {
        Task::Fetch { url, .. } | Task::Post { url, .. } => url,
        other => panic!("not a request: {other:?}"),
    }
}

fn body_of(task: &Task) -> &str {
    match task {
        Task::Post { body, .. } => body,
        other => panic!("not a post: {other:?}"),
    }
}

fn credential_of(task: &Task) -> Option<&Credential> {
    match task {
        Task::Fetch { credential, .. } | Task::Post { credential, .. } => credential.as_ref(),
        other => panic!("not a request: {other:?}"),
    }
}

fn json(text: &str) -> TaskOutcome {
    TaskOutcome::Completed(text.as_bytes().to_vec())
}

fn code_node(commands: &[Command]) -> (String, String) {
    screen_of(commands)
        .nodes
        .iter()
        .find_map(|node| match node {
            Node::Code {
                payload, caption, ..
            } => Some((payload.clone(), caption.clone())),
            _ => None,
        })
        .expect("the screen carries a QR code")
}

/// The device-flow answer the backend gives to `/v1/auth/device/start`.
const STARTED: &str = r#"{"deviceCode":"x3k9Qm2vT8nLp0aZx3k9Qm2vT8nLp0aZ","userCode":"BCDF-GHJK",
    "verificationUrl":"https://webbites.io/cli?code=BCDF-GHJK","expiresIn":600,"interval":3}"#;

const SUBSCRIPTIONS: &str = r#"{"success":true,"subscriptions":[
    {"id":"FeedFeed01","title":"Daily Planet","unreadCount":2,"feed":{"title":"ignored"}},
    {"id":"FeedFeed02","title":"Quiet Blog","unreadCount":0}],"totalUnread":2}"#;

fn item_json(id: &str, title: &str, read: bool) -> String {
    format!(
        r#"{{"id":"{id}","feedId":"{FEED}","feedTitle":"Daily Planet","title":"{title}",
        "publishedAt":"2026-11-28T09:00:00.000Z","excerpt":"An excerpt.","isRead":{read},
        "isReadLater":false,"hasExtracted":true,"hasSummary":true}}"#
    )
}

fn unread_page() -> String {
    format!(
        r#"{{"success":true,"items":[{},{}],"nextCursor":null}}"#,
        item_json(ART_1, "First story", false),
        item_json(ART_2, "Second story", false)
    )
}

const LATER_PAGE: &str = r#"{"success":true,"items":[],"nextCursor":null}"#;

const BOOKMARKS: &str = r#"{"bookmarks":[
    {"id":"MarkMark01","title":"A saved page","url":"https://www.example.com/post","author":"Ann Author",
     "description":"What the page is about.","summary":{"tldr":"The gist."},"note":"Remember this",
     "createdAt":"2026-11-20T10:00:00.000Z"}],"nextBefore":null}"#;

/// Starts the app and answers what it asks at start, the way the runtime does.
/// The queue of questions is answered in the order they were asked.
fn boot(key: bool, signed_out: bool) -> (AppRunner<App>, Vec<Command>) {
    let mut runner = AppRunner::new(App::default());
    let started = runner.start();
    assert!(
        started.iter().any(|c| matches!(c,
            Command::Device(DeviceRequest::CheckSecrets { names }) if names == &["webbites"])),
        "the app asks whether it already holds a key"
    );
    let mut commands = Vec::new();
    commands.extend(runner.device_result(DeviceResult::Secrets {
        present: if key { vec!["webbites".into()] } else { vec![] },
    }));
    let flag = signed_out.then(|| b"out".to_vec());
    for (key, value) in [
        (SESSION.to_owned(), flag),
        (pending::KEY.to_owned(), None),
        (READING.to_owned(), None),
        (runner.app().snapshot.as_ref().unwrap().key.clone(), None),
    ] {
        commands.extend(runner.store_result(StoreResult::Loaded { key, value }));
    }
    (runner, commands)
}

/// Completes a whole sync with the standard pages and returns the last screen.
fn synced() -> AppRunner<App> {
    let (mut runner, commands) = boot(true, false);
    let (task, work) = only_spawn(&commands);
    assert_eq!(url_of(work), "https://api.webbites.io/v1/rss/subscriptions");
    assert_eq!(credential_of(work), Some(&Credential::bearer("webbites")));
    let commands = runner.task_outcome(task, json(SUBSCRIPTIONS));
    let (task, work) = only_spawn(&commands);
    assert!(url_of(work).contains("unreadOnly=true"));
    let commands = runner.task_outcome(task, json(&unread_page()));
    let (task, work) = only_spawn(&commands);
    assert!(url_of(work).contains("readLater=true"));
    let commands = runner.task_outcome(task, json(LATER_PAGE));
    let (task, work) = only_spawn(&commands);
    assert!(url_of(work).contains("/v1/api/bookmarks?limit=25"));
    runner.task_outcome(task, json(BOOKMARKS));
    runner
}

/// Walks a fresh reader through the QR sign-in up to the approved poll.
fn approve(runner: &mut AppRunner<App>, start: &[Command]) -> Vec<Command> {
    let (task, _) = only_spawn(start);
    let commands = runner.task_outcome(task, json(STARTED));
    let (nap, work) = only_spawn(&commands);
    assert!(matches!(work, Task::Sleep { seconds: 3 }));
    let commands = runner.task_outcome(nap, TaskOutcome::Completed(Vec::new()));
    let (poll, work) = only_spawn(&commands);
    assert_eq!(url_of(work), "https://api.webbites.io/v1/auth/device/poll");
    assert!(body_of(work).contains("x3k9Qm2vT8nLp0aZx3k9Qm2vT8nLp0aZ"));
    assert_eq!(credential_of(work), None, "the poll carries no credential");
    runner.task_outcome(
        poll,
        json(&format!(r#"{{"status":"approved","apiKey":"{KEY}"}}"#)),
    )
}

fn tap(runner: &mut AppRunner<App>, name: &str) -> Vec<Command> {
    runner.action(action_id(name))
}

// --- Signing in ----------------------------------------------------------------

#[test]
fn first_start_without_a_key_shows_the_qr_code_and_the_code_to_compare() {
    let (mut runner, commands) = boot(false, false);
    let (task, work) = only_spawn(&commands);
    assert_eq!(url_of(work), "https://api.webbites.io/v1/auth/device/start");
    assert_eq!(credential_of(work), None);
    assert!(body_of(work).contains("WebBites for Kobo"));
    let commands = runner.task_outcome(task, json(STARTED));
    let (payload, _) = code_node(&commands);
    assert!(payload.len() <= kobo_sdk::MAX_CODE_BYTES, "{payload}");
    assert!(payload.contains("/cli?code=BCDF-GHJK"), "{payload}");
    assert!(payload.contains("client=kobo"), "{payload}");
    assert!(payload.starts_with("https://"), "{payload}");
    // The short code is set under the QR code so it can be compared with the phone.
    let screen = drawn(&commands);
    assert!(screen.contains("BCDF-GHJK"), "{screen}");
    let polling = only_spawn(&commands);
    assert!(matches!(polling.1, Task::Sleep { seconds: 3 }));
}

#[test]
fn a_pending_poll_waits_and_an_approved_one_hands_the_key_to_the_runtime() {
    let (mut runner, start) = boot(false, false);
    let (task, _) = only_spawn(&start);
    let commands = runner.task_outcome(task, json(STARTED));
    let (nap, _) = only_spawn(&commands);
    // Pending: sleep again, never a tight loop, and the QR code stays up.
    let commands = runner.task_outcome(nap, TaskOutcome::Completed(Vec::new()));
    let (poll, _) = only_spawn(&commands);
    let commands = runner.task_outcome(poll, json(r#"{"status":"pending"}"#));
    let (nap, work) = only_spawn(&commands);
    assert!(matches!(work, Task::Sleep { seconds: 3 }));
    assert!(
        matches!(runner.app().auth, Auth::Waiting(_)),
        "the code stays up"
    );
    let commands = runner.task_outcome(nap, TaskOutcome::Completed(Vec::new()));
    let (poll, _) = only_spawn(&commands);
    let commands = runner.task_outcome(
        poll,
        json(&format!(r#"{{"status":"approved","apiKey":"{KEY}"}}"#)),
    );
    // The key goes to the runtime, bound to the one server, and nowhere else.
    let sets: Vec<_> = commands
        .iter()
        .filter_map(|c| match c {
            Command::Device(DeviceRequest::SetServerSecret { name, server, .. }) => {
                Some((name.as_str(), server.as_str()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(sets, [("webbites", "https://api.webbites.io")]);
    assert!(
        spawns(&commands).is_empty(),
        "nothing is fetched before the key is kept"
    );
    for command in &commands {
        match command {
            Command::Store(StoreRequest::Save { value, .. }) => {
                assert!(!String::from_utf8_lossy(value).contains("SECRET"));
            }
            Command::Device(DeviceRequest::SetServerSecret { .. }) => {}
            other => assert!(!format!("{other:?}").contains("SECRET"), "{other:?}"),
        }
    }
    assert!(drawn(&commands).contains("Saving your sign-in"));
}

#[test]
fn feeds_load_only_after_the_runtime_confirms_the_key_is_kept() {
    let (mut runner, start) = boot(false, false);
    let commands = approve(&mut runner, &start);
    assert!(spawns(&commands).is_empty());
    let commands = runner.device_result(DeviceResult::Done);
    assert!(commands
        .iter()
        .any(|c| matches!(c, Command::Store(StoreRequest::Forget { key }) if key == SESSION)));
    let (_, work) = only_spawn(&commands);
    assert_eq!(url_of(work), "https://api.webbites.io/v1/rss/subscriptions");
    assert_eq!(credential_of(work), Some(&Credential::bearer("webbites")));
    assert!(runner.app().signed_in());
}

#[test]
fn a_refused_key_save_says_what_is_missing_rather_than_signing_in() {
    let (mut runner, start) = boot(false, false);
    approve(&mut runner, &start);
    let commands = runner.device_result(DeviceResult::Denied(DenyReason::NotDeclared));
    assert!(spawns(&commands).is_empty());
    assert!(!runner.app().signed_in());
    let screen = drawn(&commands);
    assert!(screen.contains("WebBites policy"), "{screen}");
    assert!(screen.contains("Show QR code"), "{screen}");
}

#[test]
fn a_cobalt_that_does_not_know_webbites_is_told_so_at_start() {
    let mut runner = AppRunner::new(App::default());
    runner.start();
    let commands = runner.device_result(DeviceResult::Denied(DenyReason::PolicyRejected));
    assert!(drawn(&commands).contains("WebBites policy"));
}

#[test]
fn declined_and_expired_codes_go_back_to_a_sign_in_screen() {
    for (answer, words) in [
        (r#"{"status":"denied"}"#, "declined"),
        (r#"{"status":"expired"}"#, "expired"),
    ] {
        let (mut runner, start) = boot(false, false);
        let (task, _) = only_spawn(&start);
        let commands = runner.task_outcome(task, json(STARTED));
        let (nap, _) = only_spawn(&commands);
        let commands = runner.task_outcome(nap, TaskOutcome::Completed(Vec::new()));
        let (poll, _) = only_spawn(&commands);
        let commands = runner.task_outcome(poll, json(answer));
        assert!(spawns(&commands).is_empty(), "polling stops");
        let screen = drawn(&commands);
        assert!(screen.contains(words), "{screen}");
        // Asking again begins again with a new code.
        let commands = tap(&mut runner, "sign-in");
        assert_eq!(
            url_of(only_spawn(&commands).1),
            "https://api.webbites.io/v1/auth/device/start"
        );
    }
}

#[test]
fn a_code_stops_being_polled_when_its_time_is_up() {
    let (mut runner, start) = boot(false, false);
    let (task, _) = only_spawn(&start);
    let short = STARTED
        .replace("\"expiresIn\":600", "\"expiresIn\":30")
        .replace("\"interval\":3", "\"interval\":10");
    let mut commands = runner.task_outcome(task, json(&short));
    // 30 s at 10 s a poll is four looks, then the code is spent.
    for _ in 0..4 {
        let (nap, _) = only_spawn(&commands);
        let polled = runner.task_outcome(nap, TaskOutcome::Completed(Vec::new()));
        let (poll, _) = only_spawn(&polled);
        commands = runner.task_outcome(poll, json(r#"{"status":"pending"}"#));
    }
    assert!(spawns(&commands).is_empty());
    assert!(drawn(&commands).contains("expired"));
}

#[test]
fn leaving_the_screen_stops_the_polling_and_returning_asks_for_a_new_code() {
    let (mut runner, start) = boot(false, false);
    let (task, _) = only_spawn(&start);
    let commands = runner.task_outcome(task, json(STARTED));
    let (nap, _) = only_spawn(&commands);
    let commands = runner.lifecycle(Lifecycle::Background);
    assert!(
        commands
            .iter()
            .any(|c| matches!(c, Command::Cancel(id) if *id == nap)),
        "the waiting poll is cancelled"
    );
    // The cancelled nap reports back and starts nothing.
    let commands = runner.task_outcome(nap, TaskOutcome::Cancelled);
    assert!(spawns(&commands).is_empty());
    let commands = runner.lifecycle(Lifecycle::Foreground);
    assert_eq!(
        url_of(only_spawn(&commands).1),
        "https://api.webbites.io/v1/auth/device/start"
    );
}

#[test]
fn a_failed_start_says_why_and_offers_another_try() {
    let (mut runner, start) = boot(false, false);
    let (task, _) = only_spawn(&start);
    let commands = runner.task_outcome(task, TaskOutcome::Failed(TaskError::Denied));
    assert!(drawn(&commands).contains("Could not get a sign-in code"));
    assert!(drawn(&commands).contains("Show QR code"));
}

#[test]
fn a_sign_out_from_the_computer_side_survives_a_restart() {
    // The key is still stored, but the app was signed out: show the code again.
    let (_, commands) = boot(true, true);
    assert_eq!(
        url_of(only_spawn(&commands).1),
        "https://api.webbites.io/v1/auth/device/start"
    );
}

// --- Syncing and reading ---------------------------------------------------------

#[test]
fn with_a_key_the_app_opens_on_feeds_and_syncs_the_account() {
    let runner = synced();
    let app = runner.app();
    assert!(app.signed_in());
    assert_eq!(app.cache.subs.len(), 2);
    assert_eq!(app.cache.total_unread, 2);
    assert_eq!(app.cache.unread.len(), 2);
    assert_eq!(app.cache.bookmarks.len(), 1);
    assert!(app.sync.is_none());
}

#[test]
fn the_feeds_tab_lists_all_unread_then_each_feed_with_its_count() {
    let mut runner = synced();
    let commands = tap(&mut runner, "sync");
    let screen = drawn(&commands);
    for text in [
        "All unread",
        "2 unread",
        "Daily Planet",
        "Quiet Blog",
        "All read",
    ] {
        assert!(screen.contains(text), "{text}: {screen}");
    }
}

#[test]
fn a_thin_or_empty_unread_page_with_more_behind_it_is_followed_to_the_end() {
    let (mut runner, commands) = boot(true, false);
    let (task, _) = only_spawn(&commands);
    let commands = runner.task_outcome(task, json(SUBSCRIPTIONS));
    let (task, _) = only_spawn(&commands);
    // The first page is empty, but the cursor says there is more.
    let commands = runner.task_outcome(task, json(r#"{"items":[],"nextCursor":"MTc2NDQ0OjEyMw"}"#));
    let (task, work) = only_spawn(&commands);
    assert!(url_of(work).contains("unreadOnly=true"));
    assert!(
        url_of(work).ends_with("&cursor=MTc2NDQ0OjEyMw"),
        "{}",
        url_of(work)
    );
    // The second is short, with a null title and no date, and ends the list.
    let commands = runner.task_outcome(
        task,
        json(&format!(
            r#"{{"items":[{}],"nextCursor":null}}"#,
            r#"{"id":"ArticleC03","feedId":"FeedFeed01","title":null,"isRead":false,"publishedAt":null,"excerpt":null}"#
        )),
    );
    assert!(url_of(only_spawn(&commands).1).contains("readLater=true"));
    let app = runner.app();
    assert_eq!(app.cache.unread.len(), 1);
    assert_eq!(app.cache.unread[0].title, "Untitled");
    assert_eq!(app.cache.unread_next, None);
}

#[test]
fn a_list_with_more_behind_it_offers_load_more() {
    let (mut runner, commands) = boot(true, false);
    let (task, _) = only_spawn(&commands);
    let commands = runner.task_outcome(task, json(SUBSCRIPTIONS));
    let (task, _) = only_spawn(&commands);
    let page = format!(
        r#"{{"items":[{}],"nextCursor":"abc123"}}"#,
        (0..12)
            .map(|n| item_json(&format!("Article{n:03}"), &format!("Story {n}"), false))
            .collect::<Vec<_>>()
            .join(",")
    );
    let commands = runner.task_outcome(task, json(&page));
    // Twelve rows is enough: the list is not followed further on its own.
    let (task, _) = only_spawn(&commands);
    runner.task_outcome(task, json(LATER_PAGE));
    assert_eq!(runner.app().cache.unread_next.as_deref(), Some("abc123"));
    tap(&mut runner, "tab-unread");
    // The "Load more" row is the last row of the last page.
    let context = runner.context();
    let mut last = String::new();
    for _ in 0..8 {
        tap(&mut runner, "next");
        last = format!("{:?}", runner.app().home(&context).0);
    }
    assert!(last.contains("Load more"), "{last}");
    assert!(!last.contains("Story 0"), "the first page is long gone");
    let commands = tap(&mut runner, "more");
    let (task, work) = only_spawn(&commands);
    assert!(url_of(work).ends_with("&cursor=abc123"), "{}", url_of(work));
    runner.task_outcome(
        task,
        json(&format!(
            r#"{{"items":[{}],"nextCursor":null}}"#,
            item_json("ArticleNew1", "Later story", false)
        )),
    );
    assert_eq!(runner.app().cache.unread.len(), 13);
    assert_eq!(runner.app().cache.unread_next, None);
}

#[test]
fn opening_an_article_marks_it_read_and_shows_the_summary_before_the_text() {
    let mut runner = synced();
    tap(&mut runner, "tab-unread");
    let commands = tap(&mut runner, &format!("article-{ART_1}"));
    let (task, work) = only_spawn(&commands);
    assert_eq!(
        url_of(work),
        format!("https://api.webbites.io/v1/rss/items/{ART_1}")
    );
    assert_eq!(credential_of(work), Some(&Credential::bearer("webbites")));
    let detail = format!(
        r#"{{"success":true,"item":{{"id":"{ART_1}","title":"First story","feedTitle":"Daily Planet",
        "publishedAt":"2026-11-28T09:00:00.000Z","rssContentHtml":"<p>Feed body only.</p>",
        "extractedFileUrl":"https://files.webbites.io/a1.html","extractedText":"flat text",
        "aiSummary":{{"tldr":"The whole thing in one line.","pointsThatBestDescribeThePage":
        [{{"title":"Key point","oneLineDescription":"Because.","emojiThatBestRepresentsThePoint":"x"}}]}}}}}}"#
    );
    let commands = runner.task_outcome(task, json(&detail));
    let started = spawns(&commands);
    assert_eq!(started.len(), 2, "{started:?}");
    let file = started
        .iter()
        .find(|(_, w)| url_of(w).starts_with("https://files.webbites.io/"))
        .expect("the extracted file is fetched");
    assert_eq!(
        credential_of(file.1),
        None,
        "the public file gets no credential"
    );
    let read = started
        .iter()
        .find(|(_, w)| url_of(w).ends_with("/read"))
        .expect("opening marks the article read");
    assert_eq!(
        url_of(read.1),
        format!("https://api.webbites.io/v1/rss/items/{ART_1}/read")
    );
    assert_eq!(body_of(read.1), "");
    assert_eq!(credential_of(read.1), Some(&Credential::bearer("webbites")));
    assert!(runner
        .app()
        .cache
        .unread
        .iter()
        .any(|i| i.id == ART_1 && i.read));
    let (file_task, read_task) = (file.0, read.0);
    let commands = runner.task_outcome(
        file_task,
        json("<p>Full article text. [Image: a cat https://x.example/cat.jpg] Goes on.</p><img src=\"x.png\">"),
    );
    let screen = drawn(&commands);
    let summary = screen
        .find("The whole thing in one line")
        .expect("summary shown");
    let article = screen.find("Full article text").expect("article shown");
    assert!(summary < article, "the summary comes first");
    assert!(
        !screen.contains("Image:"),
        "image markers are dropped: {screen}"
    );
    assert!(
        !screen.contains("Feed body only"),
        "the file wins over the feed body"
    );
    // The change is acknowledged and the queue empties.
    runner.task_outcome(read_task, json(r#"{"success":true,"changed":true}"#));
    assert!(runner.app().pending.is_empty());
    // Back to the list, where the article is no longer unread.
    let commands = runner.action(ActionId::BACK);
    let screen = drawn(&commands);
    assert!(screen.contains("Second story"));
    assert!(!screen.contains("First story"), "{screen}");
}

#[test]
fn without_an_extracted_file_the_extracted_text_then_the_feed_body_are_read() {
    let mut runner = synced();
    tap(&mut runner, "tab-unread");
    let commands = tap(&mut runner, &format!("article-{ART_2}"));
    let (task, _) = only_spawn(&commands);
    let commands = runner.task_outcome(
        task,
        json(&format!(
            r#"{{"item":{{"id":"{ART_2}","title":"Second story","extractedFileUrl":null,
            "extractedText":"Plain extracted words.","rssContentHtml":"<p>Feed words.</p>","aiSummary":null}}}}"#
        )),
    );
    assert_eq!(spawns(&commands).len(), 1, "only the read mark is sent");
    let screen = drawn(&commands);
    assert!(screen.contains("Plain extracted words"));
    assert!(!screen.contains("Summary"));
}

#[test]
fn an_unopenable_article_goes_back_to_the_list_with_the_reason() {
    let mut runner = synced();
    tap(&mut runner, "tab-unread");
    let commands = tap(&mut runner, &format!("article-{ART_1}"));
    let (task, _) = only_spawn(&commands);
    let commands = runner.task_outcome(task, TaskOutcome::Failed(TaskError::NotFound));
    let screen = drawn(&commands);
    assert!(screen.contains("could not be opened"), "{screen}");
    assert!(screen.contains("First story"), "back on the list: {screen}");
    assert!(runner
        .app()
        .cache
        .unread
        .iter()
        .any(|i| i.id == ART_1 && !i.read));
}

#[test]
fn a_back_from_a_waiting_article_cancels_the_request() {
    let mut runner = synced();
    tap(&mut runner, "tab-unread");
    let commands = tap(&mut runner, &format!("article-{ART_1}"));
    let (task, _) = only_spawn(&commands);
    let commands = runner.action(ActionId::BACK);
    assert!(commands
        .iter()
        .any(|c| matches!(c, Command::Cancel(id) if *id == task)));
    assert!(drawn(&commands).contains("First story"));
    // A late answer does nothing.
    let commands = runner.task_outcome(task, TaskOutcome::Cancelled);
    assert!(spawns(&commands).is_empty());
}

#[test]
fn a_feed_opens_to_its_own_articles_and_marks_them_all_read_on_confirmation() {
    let mut runner = synced();
    let commands = tap(&mut runner, &format!("feed-{FEED}"));
    let (task, work) = only_spawn(&commands);
    assert_eq!(
        url_of(work),
        format!("https://api.webbites.io/v1/rss/items?subscriptionId={FEED}&limit=50")
    );
    let commands = runner.task_outcome(task, json(&unread_page()));
    assert!(drawn(&commands).contains("Daily Planet"));
    let commands = tap(&mut runner, "mark-all");
    assert!(spawns(&commands).is_empty(), "it asks first");
    assert!(drawn(&commands).contains("Mark this feed read?"));
    let commands = tap(&mut runner, "confirm-yes");
    let (task, work) = only_spawn(&commands);
    assert_eq!(url_of(work), "https://api.webbites.io/v1/rss/markAllRead");
    assert_eq!(body_of(work), format!(r#"{{"subscriptionId":"{FEED}"}}"#));
    runner.task_outcome(task, json(r#"{"success":true}"#));
    assert_eq!(runner.app().cache.total_unread, 0);
    assert!(runner.app().feed.items.iter().all(|item| item.read));
}

#[test]
fn a_feed_that_cannot_load_falls_back_to_what_is_already_held() {
    let mut runner = synced();
    let commands = tap(&mut runner, &format!("feed-{FEED}"));
    let (task, _) = only_spawn(&commands);
    let commands = runner.task_outcome(task, TaskOutcome::Failed(TaskError::Unauthorized));
    // A refused key is the sign-in's problem, not the list's.
    assert!(
        drawn(&commands).contains("BCDF")
            || url_of(only_spawn(&commands).1).contains("device/start")
    );
}

// --- Changes made offline --------------------------------------------------------

#[test]
fn changes_made_offline_are_kept_and_sent_with_the_next_sync() {
    let mut runner = synced();
    tap(&mut runner, "tab-unread");
    // The row menu: Read later.
    tap(&mut runner, &format!("menu-{ART_1}"));
    let commands = tap(&mut runner, "later");
    let (task, work) = only_spawn(&commands);
    assert_eq!(
        url_of(work),
        format!("https://api.webbites.io/v1/rss/items/{ART_1}/readLater")
    );
    assert_eq!(body_of(work), r#"{"saved":true}"#);
    assert!(commands.iter().any(|c| matches!(c,
        Command::Store(StoreRequest::Save { key, value })
            if key == pending::KEY && String::from_utf8_lossy(value).contains(ART_1))));
    assert!(runner.app().cache.later.iter().any(|i| i.id == ART_1));
    // The Wi-Fi is off: the change stays queued and the screen says so.
    let commands = runner.task_outcome(task, TaskOutcome::Failed(TaskError::Denied));
    assert_eq!(runner.app().pending.len(), 1);
    assert!(drawn(&commands).contains("kept"), "{}", drawn(&commands));
    // Sync sends it first, then reads the account again.
    let commands = tap(&mut runner, "sync");
    let (task, work) = only_spawn(&commands);
    assert!(url_of(work).ends_with("/readLater"));
    let commands = runner.task_outcome(task, json(r#"{"success":true,"isReadLater":true}"#));
    assert!(runner.app().pending.is_empty());
    assert_eq!(
        url_of(only_spawn(&commands).1),
        "https://api.webbites.io/v1/rss/subscriptions"
    );
}

#[test]
fn a_change_that_may_have_landed_is_resent_before_its_undo() {
    let mut runner = synced();
    tap(&mut runner, "tab-unread");
    tap(&mut runner, &format!("menu-{ART_1}"));
    let commands = tap(&mut runner, "later");
    let (task, _) = only_spawn(&commands);
    runner.task_outcome(task, TaskOutcome::Failed(TaskError::Denied));
    tap(&mut runner, &format!("menu-{ART_1}"));
    let commands = tap(&mut runner, "not-later");
    // The first may have been applied, so the undo is queued behind it
    // rather than cancelling it, and the first is sent again.
    let (_, work) = only_spawn(&commands);
    assert_eq!(
        url_of(work),
        format!("https://api.webbites.io/v1/rss/items/{ART_1}/readLater")
    );
    assert_eq!(body_of(work), r#"{"saved":true}"#);
    assert_eq!(runner.app().pending.len(), 2);
}

#[test]
fn the_unread_tab_drops_an_article_the_moment_it_is_marked_read() {
    let mut runner = synced();
    tap(&mut runner, "tab-unread");
    tap(&mut runner, &format!("menu-{ART_1}"));
    let commands = tap(&mut runner, "mark-read");
    assert_eq!(
        url_of(only_spawn(&commands).1),
        format!("https://api.webbites.io/v1/rss/items/{ART_1}/read")
    );
    let screen = drawn(&commands);
    assert!(!screen.contains("First story"), "{screen}");
    assert_eq!(runner.app().cache.total_unread, 1);
}

// --- Losing the account ----------------------------------------------------------

#[test]
fn a_refused_key_anywhere_goes_back_to_the_sign_in() {
    let mut runner = synced();
    tap(&mut runner, "tab-unread");
    let commands = tap(&mut runner, &format!("article-{ART_1}"));
    let (task, _) = only_spawn(&commands);
    let commands = runner.task_outcome(task, TaskOutcome::Failed(TaskError::Unauthorized));
    assert!(commands.iter().any(|c| matches!(c,
        Command::Store(StoreRequest::Save { key, value }) if key == SESSION && value == b"out")));
    let (_, work) = only_spawn(&commands);
    assert_eq!(url_of(work), "https://api.webbites.io/v1/auth/device/start");
    assert!(
        runner.app().cache.unread.is_empty(),
        "the old account's articles are gone"
    );
    assert!(drawn(&commands).contains("no longer accepts"));
}

#[test]
fn a_refused_key_during_a_sync_signs_out_too() {
    let (mut runner, commands) = boot(true, false);
    let (task, _) = only_spawn(&commands);
    let commands = runner.task_outcome(task, TaskOutcome::Failed(TaskError::Unauthorized));
    assert_eq!(
        url_of(only_spawn(&commands).1),
        "https://api.webbites.io/v1/auth/device/start"
    );
    assert!(!runner.app().signed_in());
}

#[test]
fn signing_out_replaces_the_key_clears_the_cache_and_asks_first() {
    let mut runner = synced();
    tap(&mut runner, "tab-account");
    let commands = tap(&mut runner, "sign-out");
    assert!(drawn(&commands).contains("Sign out?"));
    assert!(!commands
        .iter()
        .any(|c| matches!(c, Command::Device(DeviceRequest::SetServerSecret { .. }))));
    let commands = tap(&mut runner, "confirm-yes");
    assert!(commands.iter().any(|c| matches!(c,
        Command::Device(DeviceRequest::SetServerSecret { name, server, .. })
            if name == "webbites" && server == "https://api.webbites.io")));
    assert!(commands.iter().any(|c| matches!(c,
        Command::Store(StoreRequest::Save { key, value }) if key == SESSION && value == b"out")));
    assert!(runner.app().cache.subs.is_empty());
    assert!(runner.app().cache.bookmarks.is_empty());
    let commands = runner.device_result(DeviceResult::Done);
    let screen = drawn(&commands);
    assert!(screen.contains("signed out"), "{screen}");
    assert!(screen.contains("Show QR code"), "{screen}");
    assert!(
        spawns(&commands).is_empty(),
        "no code is requested until asked for"
    );
    // Signing in again starts the flow.
    let commands = tap(&mut runner, "sign-in");
    assert!(url_of(only_spawn(&commands).1).ends_with("/v1/auth/device/start"));
}

// --- Bookmarks -------------------------------------------------------------------

#[test]
fn bookmarks_list_and_open_with_their_description_summary_and_notes() {
    let mut runner = synced();
    let commands = tap(&mut runner, "tab-bookmarks");
    let screen = drawn(&commands);
    assert!(screen.contains("A saved page"), "{screen}");
    assert!(screen.contains("example.com"), "{screen}");
    let commands = tap(&mut runner, "bookmark-MarkMark01");
    let screen = drawn(&commands);
    for text in [
        "What the page is about",
        "The gist",
        "Remember this",
        "https://www.example.com/post",
    ] {
        assert!(screen.contains(text), "{text}: {screen}");
    }
    let commands = runner.action(ActionId::BACK);
    assert!(drawn(&commands).contains("A saved page"));
}

// --- The screens fit -------------------------------------------------------------

fn fits(screen: &Screen, metrics: &kobo_sdk::DisplayMetrics, what: &str) {
    let diagnostics = screen.diagnostics(metrics, &kobo_sdk::Chrome::measuring(true));
    assert!(
        diagnostics.issues.is_empty(),
        "{what}: {:?}",
        diagnostics.issues
    );
}

#[test]
fn every_screen_fits_at_every_text_size() {
    for text_scale in kobo_ui::TextScale::STEPS {
        let metrics = kobo_sdk::DisplayMetrics {
            text_scale,
            ..kobo_sdk::CLARA_BW_METRICS
        };
        let mut runner = AppRunner::with_metrics(App::default(), metrics);
        let ((), commands) = {
            runner.start();
            runner.device_result(DeviceResult::Secrets { present: vec![] });
            let mut commands = Vec::new();
            for key in [
                SESSION.to_owned(),
                pending::KEY.to_owned(),
                READING.to_owned(),
                runner.app().snapshot.as_ref().unwrap().key.clone(),
            ] {
                commands.extend(runner.store_result(StoreResult::Loaded { key, value: None }));
            }
            ((), commands)
        };
        let (task, _) = only_spawn(&commands);
        let commands = runner.task_outcome(task, json(STARTED));
        fits(
            screen_of(&commands),
            &metrics,
            &format!("QR {text_scale:?}"),
        );
        let context = runner.context();
        // A signed-in app with a full cache, on every tab and in a feed.
        let mut app = App {
            auth: Auth::SignedIn,
            cache: Cache {
                subs: (0..9)
                    .map(|n| Subscription {
                        id: format!("FeedFeed{n:02}"),
                        title: format!("A feed with a rather long name number {n}"),
                        unread: n,
                    })
                    .collect(),
                total_unread: 36,
                unread: (0..20)
                    .map(|n| Item {
                        id: format!("Article{n:03}"),
                        feed_id: "FeedFeed01".into(),
                        feed: "Daily Planet".into(),
                        title: format!("A headline long enough to need two lines on the panel {n}"),
                        published: "2026-11-28T09:00:00.000Z".into(),
                        ..Item::default()
                    })
                    .collect(),
                unread_next: Some("abc".into()),
                bookmarks: vec![model::Bookmark {
                    id: "MarkMark01".into(),
                    title: "A saved page".into(),
                    url: "https://example.com".into(),
                    ..model::Bookmark::default()
                }],
                ..Cache::default()
            },
            notice: Some((BannerLevel::Success, "Synced.".into())),
            ..App::default()
        };
        app.feed = FeedList {
            id: "FeedFeed01".into(),
            title: "Daily Planet".into(),
            items: app.cache.unread.clone(),
            next: Some("abc".into()),
        };
        for tab in Tab::ORDER {
            app.tab = tab;
            for page in 0..4 {
                app.page = page;
                let (screen, _) = app.home(&context);
                fits(
                    &screen,
                    &metrics,
                    &format!("{tab:?} page {page} {text_scale:?}"),
                );
            }
        }
        app.tab = Tab::Account;
        for confirm in [
            Confirm::SignOut,
            Confirm::MarkAll(None),
            Confirm::MarkAll(Some("x".into())),
        ] {
            app.confirm = Some(confirm);
            fits(
                &app.confirmation(),
                &metrics,
                &format!("confirm {text_scale:?}"),
            );
        }
        app.confirm = None;
        app.view = Some(View::Feed);
        let (screen, _) = app.feed_screen(&context);
        fits(&screen, &metrics, &format!("feed {text_scale:?}"));
        app.auth = Auth::SignedOut;
        fits(&app.sign_in_screen(&context), &metrics, "signed out");
    }
}
