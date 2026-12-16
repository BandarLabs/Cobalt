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

const BOARDS: &str = r#"{"success":true,"total":2,"boards":[
    {"id":"FolderFold1","name":"A folder","kind":"folder","bookmarkCount":0},
    {"id":"BoardBoard1","name":"Reading list","kind":"board","bookmarkCount":2,"shared":false}]}"#;

const BOARD_PAGE: &str = r#"{"success":true,"board":{"id":"BoardBoard1"},"role":"owner","totalBookmarks":2,"items":[
    {"membershipId":"x","website":{"id":"MarkMark01","siteTitle":"A saved page","url":"https://www.example.com/post","siteDescription":"What the page is about.","OGImage":"https://cdn.example/m.jpg"}},
    {"membershipId":"y","website":{"id":"MarkMark02","siteTitle":"A second page","url":"https://www.example.org/two"}}]}"#;

const BOOKMARK_DETAIL: &str = r#"{"id":"MarkMark01","title":"A saved page",
    "url":"https://www.example.com/post","description":"What the page is about.",
    "summary":{"tldr":"The gist."},"note":"Remember this","extractedText":"The words the page held."}"#;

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
        (settings::KEY.to_owned(), None),
        (kept::KEY.to_owned(), None),
        (runner.app().snapshot.as_ref().unwrap().key.clone(), None),
    ] {
        commands.extend(runner.store_result(StoreResult::Loaded { key, value }));
    }
    (runner, commands)
}

/// Completes a whole sync with the standard pages and returns the last screen.
fn synced() -> AppRunner<App> {
    synced_with(SUBSCRIPTIONS)
}

fn synced_with(subscriptions: &str) -> AppRunner<App> {
    synced_drawing(subscriptions, BOOKMARKS).0
}

/// A whole sync, and what the last answer of it drew.
fn synced_drawing(subscriptions: &str, bookmarks: &str) -> (AppRunner<App>, Vec<Command>) {
    let (mut runner, commands) = boot(true, false);
    let (task, work) = only_spawn(&commands);
    assert_eq!(url_of(work), "https://api.webbites.io/v1/rss/subscriptions");
    assert_eq!(credential_of(work), Some(&Credential::bearer("webbites")));
    let commands = runner.task_outcome(task, json(subscriptions));
    let (task, work) = only_spawn(&commands);
    assert!(url_of(work).contains("unreadOnly=true"));
    let commands = runner.task_outcome(task, json(&unread_page()));
    let (task, work) = only_spawn(&commands);
    assert!(url_of(work).contains("readLater=true"));
    let commands = runner.task_outcome(task, json(LATER_PAGE));
    let (task, work) = only_spawn(&commands);
    assert!(url_of(work).contains("/v1/api/bookmarks?limit=25"));
    let commands = runner.task_outcome(task, json(bookmarks));
    let (task, work) = only_spawn(&commands);
    assert!(url_of(work).ends_with("/v1/boards"));
    let drawn = runner.task_outcome(task, json(BOARDS));
    (runner, drawn)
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
fn the_top_bar_stays_and_the_end_of_an_article_offers_the_next_one() {
    let mut runner = synced();
    tap(&mut runner, "tab-unread");
    let commands = tap(&mut runner, &format!("article-{ART_1}"));
    let (task, _) = only_spawn(&commands);
    let commands = runner.task_outcome(
        task,
        json(&format!(
            r#"{{"item":{{"id":"{ART_1}","title":"First story","extractedFileUrl":null,
            "extractedText":"Short words.","aiSummary":null}}}}"#
        )),
    );
    assert!(
        !runner.app().book.memory().expect("open").full_page,
        "the bar is kept"
    );
    assert!(drawn(&commands).contains("Short words"));
    // The reader's own switch for hiding the bar does nothing.
    runner.action(action_id(kobo_read::action::FULL_PAGE));
    assert!(!runner.app().book.memory().expect("open").full_page);
    // Turning on from the last page ends the article.
    let commands = tap(&mut runner, kobo_read::action::FORWARD);
    let screen = drawn(&commands);
    assert!(screen.contains("End of article"), "{screen}");
    assert!(screen.contains("Second story"), "{screen}");
    // Back goes to the page, forward again to the end.
    let commands = runner.action(ActionId::BACK);
    assert!(drawn(&commands).contains("Short words"));
    tap(&mut runner, kobo_read::action::FORWARD);
    // Next opens the following article, still in the same list.
    let commands = tap(&mut runner, "next-article");
    let (_, work) = only_spawn(&commands);
    assert_eq!(
        url_of(work),
        format!("https://api.webbites.io/v1/rss/items/{ART_2}")
    );
    // The last article of the list has no next, and says so.
    let commands = runner.task_outcome(
        only_spawn(&commands).0,
        json(&format!(
            r#"{{"item":{{"id":"{ART_2}","title":"Second story","extractedFileUrl":null,
            "extractedText":"More words.","aiSummary":null}}}}"#
        )),
    );
    assert!(drawn(&commands).contains("More words"));
    let commands = tap(&mut runner, kobo_read::action::FORWARD);
    let screen = drawn(&commands);
    assert!(screen.contains("last one"), "{screen}");
    assert!(!screen.contains("Next article"), "{screen}");
    let commands = tap(&mut runner, "article-list");
    assert!(!drawn(&commands).contains("End of article"));
    assert_eq!(runner.app().current(), View::Home);
}

/// Opens `ART_1` with an extracted file that names one picture, and returns
/// what the app asked for once the file arrived.
fn open_with_a_picture(runner: &mut AppRunner<App>) -> Vec<Command> {
    tap(runner, "tab-unread");
    let commands = tap(runner, &format!("article-{ART_1}"));
    let (task, _) = only_spawn(&commands);
    let detail = format!(
        r#"{{"item":{{"id":"{ART_1}","title":"First story","extractedFileUrl":"https://files.webbites.io/a1.html",
        "link":"https://news.example/story","aiSummary":null}}}}"#
    );
    let commands = runner.task_outcome(task, json(&detail));
    let file = spawns(&commands)
        .into_iter()
        .find(|(_, w)| url_of(w).starts_with("https://files.webbites.io/"))
        .map(|(id, _)| id)
        .expect("the file is fetched");
    runner.task_outcome(
        file,
        json("<p>Words.</p><img src=\"//cdn.example/cat.jpg?w=1&amp;h=2\" alt=\"A cat\"><p>More [Product: A lamp | https://shop.example/lamp] words.</p>"),
    )
}

#[test]
fn an_articles_pictures_are_fetched_from_their_own_host_without_the_key() {
    let mut runner = synced();
    let commands = open_with_a_picture(&mut runner);
    let (_, work) = only_spawn(&commands);
    assert_eq!(url_of(work), "https://cdn.example/cat.jpg?w=1&h=2");
    assert_eq!(
        credential_of(work),
        None,
        "a publisher's host never sees the key"
    );
    let screen = drawn(&commands);
    assert!(screen.contains("More A lamp words."), "{screen}");
    assert!(!screen.contains("Product:"), "{screen}");
}

#[test]
fn with_pictures_off_an_article_asks_for_none() {
    let mut runner = synced();
    tap(&mut runner, "tab-account");
    tap(&mut runner, "options");
    let commands = tap(&mut runner, "opt-images");
    assert!(commands.iter().any(|c| matches!(c,
        Command::Store(StoreRequest::Save { key, value }) if key == settings::KEY && value == b"0100;10;0")));
    assert!(!runner.app().settings.images);
    runner.action(ActionId::BACK);
    let commands = open_with_a_picture(&mut runner);
    assert!(spawns(&commands).is_empty(), "{:?}", spawns(&commands));
}

/// A one-pixel picture, the smallest thing the decoder takes.
fn png() -> Vec<u8> {
    vec![
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 0,
        0, 0, 0, 58, 126, 155, 85, 0, 0, 0, 10, 73, 68, 65, 84, 120, 156, 99, 104, 0, 0, 0, 130, 0,
        129, 119, 205, 114, 182, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ]
}

const ICON_SUBSCRIPTIONS: &str = r#"{"success":true,"totalUnread":2,"subscriptions":[
    {"id":"FeedFeed01","title":"Daily Planet","unreadCount":2,
     "feed":{"iconUrl":"https://planet.example/icon.png"}}]}"#;

#[test]
fn a_feed_leads_its_row_with_its_own_icon_fetched_once_without_the_key() {
    let (mut runner, commands) = boot(true, false);
    let (task, _) = only_spawn(&commands);
    let commands = runner.task_outcome(task, json(ICON_SUBSCRIPTIONS));
    assert_eq!(
        runner.app().cache.subs[0].icon,
        "https://planet.example/icon.png"
    );
    // The sync goes on, and the cache is looked in before the network.
    assert!(spawns(&commands)
        .iter()
        .any(|(_, work)| url_of(work).contains("unreadOnly=true")));
    assert!(spawns(&commands)
        .iter()
        .all(|(_, work)| url_of(work) != "https://planet.example/icon.png"));
    let key = kobo_sdk::cache_key("icon-FeedFeed01");
    assert!(commands
        .iter()
        .any(|c| matches!(c, Command::Store(StoreRequest::Load { key: k }) if *k == key)));
    // Not there: it is fetched, with no credential, and then kept.
    let commands = runner.store_result(StoreResult::Loaded {
        key: key.clone(),
        value: None,
    });
    let (task, icon) = only_spawn(&commands);
    assert_eq!(url_of(icon), "https://planet.example/icon.png");
    assert_eq!(
        credential_of(icon),
        None,
        "a publisher's host never sees the key"
    );
    let commands = runner.task_outcome(task, TaskOutcome::Completed(png()));
    assert!(commands.iter().any(|c| matches!(c,
        Command::Store(StoreRequest::Save { key: k, value }) if *k == key && *value == png())));
    assert!(runner.app().thumbs.picture("icon-FeedFeed01").is_some());
}

#[test]
fn a_kept_icon_is_drawn_from_the_cache_with_no_network() {
    let (mut runner, commands) = boot(true, false);
    let (task, _) = only_spawn(&commands);
    runner.task_outcome(task, json(ICON_SUBSCRIPTIONS));
    let commands = runner.store_result(StoreResult::Loaded {
        key: kobo_sdk::cache_key("icon-FeedFeed01"),
        value: Some(png()),
    });
    assert!(
        spawns(&commands)
            .iter()
            .all(|(_, work)| url_of(work) != "https://planet.example/icon.png"),
        "{:?}",
        spawns(&commands)
    );
    assert!(runner.app().thumbs.picture("icon-FeedFeed01").is_some());
}

#[test]
fn the_options_page_has_its_switches_and_a_way_back() {
    let mut runner = synced();
    tap(&mut runner, "tab-account");
    let commands = tap(&mut runner, "options");
    let screen = drawn(&commands);
    for words in [
        "Pictures in articles",
        "Pictures in lists",
        "Cards instead of rows",
        "Keep articles offline",
    ] {
        assert!(screen.contains(words), "{words}: {screen}");
    }
    assert!(
        runner.app().settings.thumbnails,
        "pictures in lists start on"
    );
    tap(&mut runner, "opt-thumbnails");
    tap(&mut runner, "opt-offline");
    assert!(!runner.app().settings.thumbnails && runner.app().settings.offline);
    let commands = runner.action(ActionId::BACK);
    assert!(
        drawn(&commands).contains("Reading options"),
        "Account lists the page it leads to"
    );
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
fn a_mark_all_reply_that_arrives_after_another_feed_opened_leaves_that_feed_unread() {
    let mut runner = synced();
    let commands = tap(&mut runner, &format!("feed-{FEED}"));
    let (task, _) = only_spawn(&commands);
    runner.task_outcome(task, json(&unread_page()));
    tap(&mut runner, "mark-all");
    let commands = tap(&mut runner, "confirm-yes");
    let (marking, _) = only_spawn(&commands);
    // Before the server answers, the reader goes back and opens the other feed.
    runner.action(ActionId::BACK);
    let commands = tap(&mut runner, "feed-FeedFeed02");
    let (task, work) = only_spawn(&commands);
    assert!(url_of(work).contains("subscriptionId=FeedFeed02"));
    let quiet = item_json("QuietPost01", "A quiet story", false).replace(FEED, "FeedFeed02");
    runner.task_outcome(
        task,
        json(&format!(
            r#"{{"success":true,"items":[{quiet}],"nextCursor":null}}"#
        )),
    );
    runner.task_outcome(marking, json(r#"{"success":true}"#));
    let app = runner.app();
    assert_eq!(app.feed.id, "FeedFeed02");
    assert!(
        app.feed.items.iter().all(|item| !item.read),
        "the open feed was not the one marked"
    );
    assert!(app
        .cache
        .unread
        .iter()
        .filter(|item| item.feed_id == FEED)
        .all(|item| item.read));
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
fn the_library_lists_saved_bookmarks_and_boards() {
    let mut runner = synced();
    let screen = drawn(&tap(&mut runner, "tab-bookmarks"));
    // The boards and the bookmarks themselves, with no submenu between.
    for text in ["Reading list", "2 bookmarks", "A saved page", "example.com"] {
        assert!(screen.contains(text), "{text}: {screen}");
    }
    assert!(!screen.contains("Saved bookmarks"), "{screen}");
}

#[test]
fn a_bookmarks_preview_picture_is_fetched_beside_it_without_the_key() {
    let with_image = BOOKMARKS.replace(
        r#""title":"A saved page""#,
        r#""title":"A saved page","image":"https://cdn.example/preview.jpg""#,
    );
    let (mut runner, _) = synced_drawing(SUBSCRIPTIONS, &with_image);
    let commands = tap(&mut runner, "tab-bookmarks");
    let (_, work) = only_spawn(&commands);
    assert_eq!(url_of(work), "https://cdn.example/preview.jpg");
    assert_eq!(
        credential_of(work),
        None,
        "a publisher's host never sees the key"
    );
}

#[test]
fn lists_can_be_drawn_as_cards_and_cards_open_like_rows() {
    let mut runner = synced();
    tap(&mut runner, "tab-account");
    let commands = tap(&mut runner, "options");
    assert!(drawn(&commands).contains("Cards instead of rows"));
    let commands = tap(&mut runner, "opt-grid");
    assert!(commands.iter().any(|c| matches!(c,
        Command::Store(StoreRequest::Save { key, value })
            if key == settings::KEY && value == b"1101;10;0")));
    runner.action(ActionId::BACK);
    for tab in ["tab-feeds", "tab-unread", "tab-bookmarks"] {
        let screen = drawn(&tap(&mut runner, tab));
        assert!(screen.contains("TileGrid"), "{tab}: {screen}");
    }
    tap(&mut runner, "tab-unread");
    let commands = tap(&mut runner, &format!("article-{ART_1}"));
    let (_, work) = only_spawn(&commands);
    assert!(url_of(work).ends_with(&format!("/v1/rss/items/{ART_1}")));
}

#[test]
fn a_bookmark_opens_whole_with_its_notes_and_saved_text() {
    let mut runner = synced();
    tap(&mut runner, "tab-bookmarks");
    let commands = tap(&mut runner, "bookmark-MarkMark01");
    let (task, work) = only_spawn(&commands);
    assert_eq!(
        url_of(work),
        "https://api.webbites.io/v1/api/bookmarks/MarkMark01"
    );
    assert_eq!(credential_of(work), Some(&Credential::bearer("webbites")));
    let commands = runner.task_outcome(task, json(BOOKMARK_DETAIL));
    let screen = drawn(&commands);
    for text in [
        "What the page is about",
        "The gist",
        "Remember this",
        "The words the page held",
        "https://www.example.com/post",
    ] {
        assert!(screen.contains(text), "{text}: {screen}");
    }
    let commands = runner.action(ActionId::BACK);
    assert!(drawn(&commands).contains("A saved page"));
}

#[test]
fn a_bookmark_that_cannot_be_fetched_opens_with_what_the_list_held() {
    let mut runner = synced();
    tap(&mut runner, "tab-bookmarks");
    let commands = tap(&mut runner, "bookmark-MarkMark01");
    let (task, _) = only_spawn(&commands);
    let commands = runner.task_outcome(task, TaskOutcome::Failed(TaskError::Denied));
    let screen = drawn(&commands);
    for text in ["What the page is about", "The gist", "Remember this"] {
        assert!(screen.contains(text), "{text}: {screen}");
    }
}

#[test]
fn a_board_opens_its_bookmarks_and_can_be_kept_offline() {
    let mut runner = synced();
    tap(&mut runner, "tab-bookmarks");
    let commands = tap(&mut runner, "board-BoardBoard1");
    let (task, work) = only_spawn(&commands);
    assert!(url_of(work).contains("/v1/boards/BoardBoard1?limit="));
    let screen = drawn(&runner.task_outcome(task, json(BOARD_PAGE)));
    for text in [
        "Reading list",
        "A saved page",
        "A second page",
        "Keep offline",
    ] {
        assert!(screen.contains(text), "{text}: {screen}");
    }
    // Keeping it fetches the list again and holds it.
    let commands = tap(&mut runner, "board-offline");
    let (task, work) = only_spawn(&commands);
    assert!(url_of(work).contains("/v1/boards/BoardBoard1?limit="));
    runner.task_outcome(task, json(BOARD_PAGE));
    assert_eq!(runner.app().cache.offline, ["BoardBoard1"]);
    assert_eq!(runner.app().cache.board_lists.len(), 1);
    // Letting it go drops what was held.
    tap(&mut runner, "board-offline");
    assert!(runner.app().cache.offline.is_empty());
    assert!(runner.app().cache.board_lists.is_empty());
}

#[test]
fn offline_settings_choose_how_many_and_how_recent() {
    let mut runner = synced();
    tap(&mut runner, "tab-account");
    tap(&mut runner, "options");
    let screen = drawn(&tap(&mut runner, "offline-settings"));
    for text in ["Latest articles to keep", "Offline reading", "Month"] {
        assert!(screen.contains(text), "{text}: {screen}");
    }
    let commands = tap(&mut runner, "keep-20");
    assert!(commands.iter().any(|c| matches!(c,
        Command::Store(StoreRequest::Save { key, value }) if key == settings::KEY && value == b"1100;20;0")));
    let commands = tap(&mut runner, "age-7");
    assert!(commands.iter().any(|c| matches!(c,
        Command::Store(StoreRequest::Save { key, value }) if key == settings::KEY && value == b"1100;20;7")));
    assert_eq!(runner.app().settings.keep_latest, 20);
    assert_eq!(runner.app().settings.max_age_days, 7);
    // Back goes to the options, and back again to the account.
    runner.action(ActionId::BACK);
    assert_eq!(runner.app().current(), View::Options);
}

#[test]
fn an_article_is_kept_only_when_recent_enough() {
    let day = 86_400_000;
    let now = kobo_sdk::when::stamp_millis("2026-11-30T12:00:00Z").expect("a stamp");
    assert!(within_days("2026-11-30T08:00:00.000Z", 1, Some(now)));
    assert!(!within_days("2026-11-28T08:00:00.000Z", 1, Some(now)));
    assert!(within_days("2026-11-28T08:00:00.000Z", 3, Some(now)));
    assert!(!within_days(
        "2026-10-01T08:00:00.000Z",
        30,
        Some(now + day)
    ));
    // Any age, an unreadable date and no clock all keep it.
    assert!(within_days("2020-01-01T00:00:00Z", 0, Some(now)));
    assert!(within_days("soon", 1, Some(now)));
    assert!(within_days("2020-01-01T00:00:00Z", 1, None));
}

#[test]
fn the_newest_articles_are_kept_up_to_the_limit_and_the_oldest_go() {
    let mut runner = synced();
    {
        let app = runner.app_mut();
        app.settings.offline = true;
        app.settings.keep_latest = 5;
        app.cache.unread = (0..8)
            .map(|n| Item {
                id: format!("Article{n:03}"),
                feed_id: "FeedFeed01".into(),
                published: format!("2026-11-{:02}T09:00:00.000Z", 10 + n),
                ..Item::default()
            })
            .collect();
    }
    let ids = runner.app().offline_wanted();
    // The five newest, newest first: published on the 17th down to the 13th.
    assert_eq!(
        ids,
        [
            "Article007",
            "Article006",
            "Article005",
            "Article004",
            "Article003"
        ]
    );
    // Taking one off the front of a longer limit lets the oldest drop out.
    runner.app_mut().settings.keep_latest = 10;
    assert_eq!(runner.app().offline_wanted().len(), 8);
}

#[test]
fn a_feed_kept_offline_does_not_count_towards_the_limit() {
    let mut runner = synced();
    tap(&mut runner, "tab-feeds");
    let commands = tap(&mut runner, "feed-FeedFeed01");
    let (task, _) = only_spawn(&commands);
    runner.task_outcome(task, json(&unread_page()));
    // Turning it on asks for the feed's latest and holds them.
    let commands = tap(&mut runner, "feed-offline");
    let (task, work) = only_spawn(&commands);
    assert!(
        url_of(work).contains("subscriptionId=FeedFeed01"),
        "{}",
        url_of(work)
    );
    runner.task_outcome(task, json(&unread_page()));
    assert_eq!(runner.app().cache.offline_feeds, ["FeedFeed01"]);
    assert_eq!(runner.app().cache.feed_lists.len(), 1);
    {
        let app = runner.app_mut();
        app.settings.offline = true;
        app.settings.keep_latest = 5;
        app.cache.unread = (0..8)
            .map(|n| Item {
                id: format!("Article{n:03}"),
                feed_id: "FeedFeed02".into(),
                published: format!("2026-11-{:02}T09:00:00.000Z", 10 + n),
                ..Item::default()
            })
            .collect();
    }
    let ids = runner.app().offline_wanted();
    assert_eq!(
        ids.len(),
        5 + 2,
        "five latest, and the feed's own two: {ids:?}"
    );
    assert!(ids.contains(&ART_1.to_owned()) && ids.contains(&ART_2.to_owned()));
    // The feed stays kept when the reader turns the latest off entirely.
    runner.app_mut().settings.offline = false;
    assert_eq!(runner.app().offline_wanted().len(), 2);
    // Letting it go drops it.
    tap(&mut runner, "feed-offline");
    assert!(runner.app().cache.offline_feeds.is_empty());
    assert!(runner.app().cache.feed_lists.is_empty());
}

fn page_of(from: usize, count: usize, next: Option<&str>) -> String {
    let items: Vec<String> = (from..from + count)
        .map(|n| item_json(&format!("Story{n:05}"), "A story", false))
        .collect();
    let next = next.map_or("null".to_owned(), |cursor| format!("\"{cursor}\""));
    format!(
        r#"{{"success":true,"items":[{}],"nextCursor":{next}}}"#,
        items.join(",")
    )
}

#[test]
fn a_feed_kept_offline_is_followed_page_by_page_up_to_two_hundred() {
    let mut runner = synced();
    tap(&mut runner, "tab-feeds");
    let commands = tap(&mut runner, "feed-FeedFeed01");
    let (task, _) = only_spawn(&commands);
    runner.task_outcome(task, json(&unread_page()));
    let mut commands = tap(&mut runner, "feed-offline");
    // Four pages of fifty, then nothing more is asked for.
    for page in 0..4 {
        let (task, work) = only_spawn(&commands);
        if page > 0 {
            assert!(url_of(work).contains("cursor=Cursor"), "{}", url_of(work));
        }
        let next = (page < 3).then(|| format!("Cursor{page}"));
        commands = runner.task_outcome(task, json(&page_of(page * 50, 50, next.as_deref())));
    }
    let held = runner
        .app()
        .cache
        .feed_lists
        .first()
        .map(|(_, items)| items.len());
    assert_eq!(held, Some(200));
    assert_eq!(runner.app().offline_wanted().len(), 200);
}

const EXTRACTING: &str = r#"{"success":true,"totalUnread":2,"subscriptions":[
    {"id":"FeedFeed01","title":"Daily Planet","unreadCount":2,"extractionEnabled":true},
    {"id":"FeedFeed02","title":"Quiet Blog","unreadCount":0}]}"#;

#[test]
fn a_feed_with_extraction_on_has_its_full_text_asked_for_before_the_article_opens() {
    let mut runner = synced_with(EXTRACTING);
    tap(&mut runner, "tab-unread");
    let commands = tap(&mut runner, &format!("article-{ART_1}"));
    let (task, _) = only_spawn(&commands);
    let bare = format!(
        r#"{{"item":{{"id":"{ART_1}","title":"First story","extractedFileUrl":null,
        "extractedText":null,"rssContentHtml":"<p>Feed teaser.</p>","aiSummary":null}}}}"#
    );
    let commands = runner.task_outcome(task, json(&bare));
    let (task, work) = only_spawn(&commands);
    assert_eq!(
        url_of(work),
        format!("https://api.webbites.io/v1/rss/items/{ART_1}/extract")
    );
    assert_eq!(body_of(work), "{}");
    assert_eq!(credential_of(work), Some(&Credential::bearer("webbites")));
    // The article is read again, and now has its text.
    let commands = runner.task_outcome(task, json(r#"{"success":true,"status":"done"}"#));
    let (task, work) = only_spawn(&commands);
    assert_eq!(
        url_of(work),
        format!("https://api.webbites.io/v1/rss/items/{ART_1}")
    );
    let full = format!(
        r#"{{"item":{{"id":"{ART_1}","title":"First story","extractedFileUrl":null,
        "extractedText":"The whole article.","rssContentHtml":"<p>Feed teaser.</p>","aiSummary":null}}}}"#
    );
    let commands = runner.task_outcome(task, json(&full));
    let screen = drawn(&commands);
    assert!(screen.contains("The whole article"), "{screen}");
    assert!(!screen.contains("Feed teaser"), "{screen}");
}

#[test]
fn a_failed_extraction_falls_back_to_what_the_feed_sent() {
    let mut runner = synced_with(EXTRACTING);
    tap(&mut runner, "tab-unread");
    let commands = tap(&mut runner, &format!("article-{ART_1}"));
    let (task, _) = only_spawn(&commands);
    let bare = format!(
        r#"{{"item":{{"id":"{ART_1}","title":"First story","extractedFileUrl":null,
        "rssContentHtml":"<p>Feed teaser.</p>","aiSummary":null}}}}"#
    );
    let commands = runner.task_outcome(task, json(&bare));
    let (task, _) = only_spawn(&commands);
    // An upgrade-needed refusal, or any failure, still opens the article.
    let commands = runner.task_outcome(task, TaskOutcome::Failed(TaskError::NotFound));
    assert!(drawn(&commands).contains("Feed teaser"));
    assert_eq!(runner.app().current(), View::Reading);
}

#[test]
fn a_server_that_refuses_the_key_on_boards_does_not_sign_the_reader_out() {
    let (mut runner, commands) = boot(true, false);
    let (task, _) = only_spawn(&commands);
    let commands = runner.task_outcome(task, json(SUBSCRIPTIONS));
    let (task, _) = only_spawn(&commands);
    let commands = runner.task_outcome(task, json(&unread_page()));
    let (task, _) = only_spawn(&commands);
    let commands = runner.task_outcome(task, json(LATER_PAGE));
    let (task, _) = only_spawn(&commands);
    let commands = runner.task_outcome(task, json(BOOKMARKS));
    let (task, work) = only_spawn(&commands);
    assert!(url_of(work).ends_with("/v1/boards"));
    let commands = runner.task_outcome(task, TaskOutcome::Failed(TaskError::Unauthorized));
    assert!(runner.app().signed_in(), "{}", drawn(&commands));
    assert!(runner.app().sync.is_none());
    assert_eq!(runner.app().cache.subs.len(), 2);
}

#[test]
fn a_board_that_cannot_be_fetched_is_not_kept() {
    let mut runner = synced();
    tap(&mut runner, "tab-bookmarks");
    let commands = tap(&mut runner, "board-BoardBoard1");
    let (task, _) = only_spawn(&commands);
    runner.task_outcome(task, json(BOARD_PAGE));
    let commands = tap(&mut runner, "board-offline");
    let (task, _) = only_spawn(&commands);
    runner.task_outcome(task, TaskOutcome::Failed(TaskError::Denied));
    assert!(runner.app().cache.offline.is_empty());
}

#[test]
fn a_new_note_is_typed_sent_and_followed_by_a_sync() {
    let mut runner = synced();
    tap(&mut runner, "tab-bookmarks");
    tap(&mut runner, "new-note");
    let commands = runner.type_text("  Buy milk  ");
    let (task, work) = only_spawn(&commands);
    assert_eq!(url_of(work), "https://api.webbites.io/v1/content/saveNote");
    assert_eq!(body_of(work), r#"{"textNote":"<p>Buy milk</p>"}"#);
    assert_eq!(credential_of(work), Some(&Credential::bearer("webbites")));
    let commands = runner.task_outcome(task, json(r#"{"id":"NoteNote01"}"#));
    assert!(
        spawns(&commands)
            .iter()
            .any(|(_, work)| url_of(work).contains("/v1/rss/subscriptions")),
        "the account is read again to show the note"
    );
}

#[test]
fn a_note_that_fails_to_save_is_put_back_in_the_field() {
    let mut runner = synced();
    tap(&mut runner, "tab-bookmarks");
    tap(&mut runner, "new-note");
    let commands = runner.type_text("Buy milk");
    let (task, _) = only_spawn(&commands);
    let commands = runner.task_outcome(task, TaskOutcome::Failed(TaskError::Denied));
    assert!(
        drawn(&commands).contains("Could not save the note"),
        "{}",
        drawn(&commands)
    );
    assert!(runner.app().note.is_open());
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
#[allow(clippy::too_many_lines)]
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
                        icon: "https://cdn.example/icon.png".into(),
                        extraction: false,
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
        // Rows with a picture beside them, which is narrower text.
        app.settings.thumbnails = true;
        for item in app.cache.unread.iter_mut().step_by(2) {
            item.image = "https://cdn.example/a.jpg".into();
        }
        for tab in [Tab::Feeds, Tab::Unread] {
            app.tab = tab;
            for page in 0..4 {
                app.page = page;
                let (screen, _) = app.home(&context);
                fits(
                    &screen,
                    &metrics,
                    &format!("{tab:?} pictures page {page} {text_scale:?}"),
                );
            }
        }
        for offline in [false, true] {
            app.settings.offline = offline;
            fits(
                &app.options_screen(),
                &metrics,
                &format!("options {offline} {text_scale:?}"),
            );
        }
        // The library with boards, a board, and the note field.
        app.cache.boards = (0..9)
            .map(|n| model::Board {
                id: format!("BoardBoard{n}"),
                name: format!("A board with a rather long name number {n}"),
                count: n * 7,
            })
            .collect();
        app.cache.offline = vec!["BoardBoard1".into()];
        app.tab = Tab::Bookmarks;
        for page in 0..4 {
            app.page = page;
            let (screen, _) = app.home(&context);
            fits(
                &screen,
                &metrics,
                &format!("library page {page} {text_scale:?}"),
            );
        }
        app.board = BoardList {
            id: "BoardBoard1".into(),
            name: "A board with a rather long name number 1".into(),
            items: (0..12)
                .map(|n| model::Bookmark {
                    id: format!("Mark{n:06}"),
                    title: format!("A saved page with a long enough title to wrap {n}"),
                    url: "https://example.com/a/long/path".into(),
                    ..model::Bookmark::default()
                })
                .collect(),
            total: 30,
        };
        app.view = Some(View::Board);
        for page in 0..4 {
            app.page = page;
            let (screen, _) = app.board_screen(&context);
            fits(
                &screen,
                &metrics,
                &format!("board page {page} {text_scale:?}"),
            );
        }
        // The same lists as cards.
        app.settings.grid = true;
        app.cache.bookmarks = (0..12)
            .map(|n| model::Bookmark {
                id: format!("Mark{n:06}"),
                title: format!("A saved page with a long enough title to wrap {n}"),
                url: "https://example.com/a/long/path".into(),
                image: "https://cdn.example/a.jpg".into(),
                ..model::Bookmark::default()
            })
            .collect();
        for tab in [Tab::Feeds, Tab::Unread, Tab::Later, Tab::Bookmarks] {
            app.view = None;
            app.tab = tab;
            for page in 0..4 {
                app.page = page;
                let (screen, _) = app.home(&context);
                fits(
                    &screen,
                    &metrics,
                    &format!("cards {tab:?} {page} {text_scale:?}"),
                );
            }
        }
        app.view = Some(View::Board);
        for page in 0..4 {
            app.page = page;
            let (screen, _) = app.board_screen(&context);
            fits(
                &screen,
                &metrics,
                &format!("cards board {page} {text_scale:?}"),
            );
        }
        app.settings.grid = false;
        app.view = None;
        app.page = 0;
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
        app.cache.offline_feeds = vec!["FeedFeed01".into()];
        let (screen, _) = app.feed_screen(&context);
        fits(&screen, &metrics, &format!("feed offline {text_scale:?}"));
        for offline in [false, true] {
            app.settings.offline = offline;
            fits(
                &app.offline_screen(),
                &metrics,
                &format!("offline settings {offline} {text_scale:?}"),
            );
        }
        app.reading_title = "A headline long enough to need two lines on the panel".into();
        for next in [
            None,
            Some(NextUp {
                id: "Article001".into(),
                title: "A headline long enough to need two lines on the panel".into(),
                bookmark: false,
            }),
        ] {
            app.next_up = next;
            fits(&app.end_screen(), &metrics, &format!("end {text_scale:?}"));
        }
        app.auth = Auth::SignedOut;
        fits(&app.sign_in_screen(&context), &metrics, "signed out");
    }
}
