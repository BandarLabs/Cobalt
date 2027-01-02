use super::{App, View, HOLD, PAIRED};
use kobo_mirror_format::{join, Header, Kind, Section, Wish};
use kobo_sdk::{action_id, AppRunner, Command, StoreResult, Task, TaskError, TaskId, TaskOutcome};

const AT_HOME: &str = "192.168.1.5:9331";

/// A book of `count` numbered paragraphs, each long enough that a panel
/// holds a handful, with `extra` paragraphs before them.
fn book(extra: usize, count: usize) -> Vec<u8> {
    let sentence = "It sits by the water and waits for a fish to come near. ";
    book_saying("Paragraph number", sentence, extra, count)
}

fn book_saying(opening: &str, sentence: &str, extra: usize, count: usize) -> Vec<u8> {
    use kobo_doc::epub::{write_publication, Page, Publication};
    let mut body = String::from("<h1>The kingfisher</h1>");
    for number in 0..extra {
        body.push_str(&format!("<p>Added line {number}.</p>"));
    }
    for number in 0..count {
        body.push_str(&format!(
            "<p>{opening} {number} opens here. {}</p>",
            sentence.repeat(6)
        ));
    }
    write_publication(&Publication {
        title: "The kingfisher".into(),
        language: "en".into(),
        pages: vec![Page {
            title: "The kingfisher".into(),
            body,
        }],
        ..Publication::default()
    })
    .expect("a book")
}

fn header(id: &str, key: &str, place: &str) -> Header {
    Header {
        id: id.into(),
        key: key.into(),
        title: key.into(),
        source: "Safari".into(),
        kind: Kind::Book,
        place: place.into(),
        sections: Vec::new(),
    }
}

fn envelope(sequence: u64, whole: bool, header: &Header, body: &[u8]) -> TaskOutcome {
    let envelope = kobo_json::ObjectBuilder::new()
        .set("seq", sequence.to_string())
        .set("heard", true)
        .set("whole", whole)
        .set("page", header.to_value())
        .build();
    TaskOutcome::Completed(join(&envelope, body))
}

/// The address of the last request for a page, and its task.
fn asked(commands: &[Command]) -> Option<(TaskId, String)> {
    commands.iter().rev().find_map(|command| match command {
        Command::Spawn {
            task,
            work: Task::Fetch { url, .. },
        } => Some((*task, url.clone())),
        _ => None,
    })
}

/// Lets the page be laid out to its end, as it is between taps.
fn lay_out(runner: &mut AppRunner<App>, commands: &[Command]) {
    let mut ahead = commands.to_vec();
    while let Some(command) = ahead.pop() {
        if let Command::Spawn {
            task,
            work: Task::Sleep { seconds: 0 },
        } = command
        {
            ahead.extend(runner.task_outcome(task, TaskOutcome::Completed(Vec::new())));
        }
    }
    let reader = runner.app().book.reader().expect("a book");
    assert!(!reader.layout_pending());
}

/// A runner paired with a computer, and its first request.
fn paired() -> (AppRunner<App>, TaskId, String) {
    let mut runner = AppRunner::new(App::default());
    let _ = runner.start();
    let _ = runner.store_result(StoreResult::Loaded {
        key: super::READING.into(),
        value: None,
    });
    let _ = runner.store_result(StoreResult::Loaded {
        key: super::HOSTS.into(),
        value: None,
    });
    let commands = runner.store_result(StoreResult::Loaded {
        key: PAIRED.into(),
        value: Some(format!("{AT_HOME}|abc123\n").into_bytes()),
    });
    let (task, url) = asked(&commands).expect("pairing starts the first request");
    (runner, task, url)
}

fn page_now(runner: &AppRunner<App>) -> usize {
    runner.app().book.reader().expect("a book").page_number()
}

fn words_now(runner: &AppRunner<App>) -> String {
    let reader = runner.app().book.reader().expect("a book");
    let page: Vec<&str> = reader
        .page()
        .iter()
        .map(|piece| piece.text.as_str())
        .collect();
    page.join("\n")
}

#[test]
fn a_paired_reader_asks_for_the_page_in_front_and_holds_the_request_open() {
    let (_, _, url) = paired();
    assert_eq!(
        url,
        format!("https://{AT_HOME}/mirror?token=abc123&seq=0&page=&wait=25")
    );
}

#[test]
fn a_page_opens_where_the_owner_is_in_it_and_the_next_is_asked_for_at_once() {
    let (mut runner, task, _) = paired();
    let place = "Paragraph number 40 opens here.";
    let commands = runner.task_outcome(
        task,
        envelope(3, true, &header("a", "tab", place), &book(0, 60)),
    );
    assert!(words_now(&runner).contains("number 40 opens"));
    let (_, url) = asked(&commands).expect("asked again");
    assert!(url.contains("&seq=3&page=a&"), "{url}");
}

#[test]
fn scrolling_on_the_computer_turns_the_page_only_when_it_leaves_the_one_showing() {
    let (mut runner, task, _) = paired();
    let commands = runner.task_outcome(
        task,
        envelope(1, true, &header("a", "tab", ""), &book(0, 60)),
    );
    let (task, _) = asked(&commands).expect("asked again");
    let here = header("a", "tab", "Paragraph number 0 opens here.");
    let commands = runner.task_outcome(task, envelope(2, false, &here, b""));
    assert_eq!(page_now(&runner), 1);
    let (task, _) = asked(&commands).expect("asked again");
    let there = header("a", "tab", "Paragraph number 30 opens here.");
    let _ = runner.task_outcome(task, envelope(3, false, &there, b""));
    assert!(words_now(&runner).contains("number 30 opens"));
}

#[test]
fn the_same_page_sent_again_with_its_pictures_keeps_the_place_in_it() {
    let (mut runner, task, _) = paired();
    let commands = runner.task_outcome(
        task,
        envelope(1, true, &header("a", "tab", ""), &book(0, 60)),
    );
    let (task, _) = asked(&commands).expect("asked again");
    for _ in 0..4 {
        let _ = runner.action(action_id(kobo_read::action::FORWARD));
    }
    let before = words_now(&runner);
    let first = before.lines().next().expect("words").to_owned();
    let _ = runner.task_outcome(
        task,
        envelope(2, true, &header("b", "tab", ""), &book(9, 60)),
    );
    assert!(words_now(&runner).contains(&first), "{first}");
}

#[test]
fn going_back_to_a_tab_goes_back_to_the_place_read_to_in_it() {
    let (mut runner, task, _) = paired();
    let commands = runner.task_outcome(
        task,
        envelope(1, true, &header("a", "one", ""), &book(0, 60)),
    );
    let (task, _) = asked(&commands).expect("asked again");
    for _ in 0..5 {
        let _ = runner.action(action_id(kobo_read::action::FORWARD));
    }
    let (left, words) = (page_now(&runner), words_now(&runner));
    let commands = runner.task_outcome(
        task,
        envelope(2, true, &header("b", "two", ""), &book(1, 9)),
    );
    assert_eq!(page_now(&runner), 1);
    let (task, _) = asked(&commands).expect("asked again");
    let commands = runner.task_outcome(
        task,
        envelope(3, true, &header("a", "one", ""), &book(0, 60)),
    );
    assert_eq!(words_now(&runner), words, "before the rest is laid out");
    lay_out(&mut runner, &commands);
    assert_eq!(words_now(&runner), words, "and after");
    assert_eq!(page_now(&runner), left);
}

#[test]
fn a_long_page_opens_under_its_title_before_all_of_it_is_laid_out() {
    let (mut runner, task, _) = paired();
    let long = book(0, 4000);
    let place = "Paragraph number 0 opens here. It sits by the water";
    let commands = runner.task_outcome(task, envelope(1, true, &header("a", "one", place), &long));
    let reader = runner.app().book.reader().expect("a book");
    assert!(reader.layout_pending());
    assert_eq!(page_now(&runner), 1);
    let before = words_now(&runner);
    lay_out(&mut runner, &commands);
    assert_eq!(words_now(&runner), before);
}

#[test]
fn a_page_seen_lately_is_put_back_up_without_being_sent_again() {
    let (mut runner, task, _) = paired();
    let one = header("a", "one", "");
    let commands = runner.task_outcome(task, envelope(1, true, &one, &book(0, 9)));
    let (task, _) = asked(&commands).expect("asked again");
    let words = words_now(&runner);
    let two = header("b", "two", "");
    let commands = runner.task_outcome(task, envelope(2, true, &two, &book(3, 9)));
    let (task, url) = asked(&commands).expect("asked again");
    assert!(url.contains("&page=a,b&"), "{url}");
    assert_ne!(words_now(&runner), words);
    let commands = runner.task_outcome(task, envelope(3, false, &one, b""));
    assert_eq!(words_now(&runner), words);
    let (task, _) = asked(&commands).expect("asked again");
    // One it was told it has and has not is asked for from the start.
    let lost = header("c", "three", "");
    let commands = runner.task_outcome(task, envelope(4, false, &lost, b""));
    assert_eq!(words_now(&runner), words);
    let (_, url) = asked(&commands).expect("asked again");
    assert!(url.contains("&seq=0&"), "{url}");
}

/// Pages changed faster than one could be laid out filled every place there
/// was for work, and the next request found none. Neither did the pause to
/// try again in, and the reader sat on that page for good.
#[test]
fn pages_changed_in_a_hurry_never_leave_the_reader_without_a_request() {
    let (mut runner, mut task, _) = paired();
    let mut working = Vec::new();
    for sequence in 1.. {
        let id = format!("page-{sequence}");
        let page = header(&id, &id, "");
        let commands = runner.task_outcome(task, envelope(sequence, true, &page, &book(0, 900)));
        working.extend(commands.iter().filter_map(|command| match command {
            Command::Spawn {
                task,
                work: Task::Sleep { .. },
            } => Some(*task),
            _ => None,
        }));
        let Some((next, _)) = asked(&commands) else {
            break;
        };
        task = next;
        assert!(sequence < 9, "work never filled the places for it");
    }
    let is_asked = working.into_iter().any(|task| {
        let commands = runner.task_outcome(task, TaskOutcome::Completed(Vec::new()));
        asked(&commands).is_some()
    });
    assert!(is_asked);
}

#[test]
fn a_page_rewritten_while_away_opens_near_where_it_was_left() {
    let (mut runner, task, _) = paired();
    let commands = runner.task_outcome(
        task,
        envelope(1, true, &header("a", "one", ""), &book(0, 60)),
    );
    let (task, _) = asked(&commands).expect("asked again");
    for _ in 0..5 {
        let _ = runner.action(action_id(kobo_read::action::FORWARD));
    }
    let left = page_now(&runner);
    let commands = runner.task_outcome(
        task,
        envelope(2, true, &header("b", "two", ""), &book(1, 9)),
    );
    let (task, _) = asked(&commands).expect("asked again");
    // The same document with every paragraph worded differently.
    let commands = runner.task_outcome(
        task,
        envelope(
            3,
            true,
            &header("a2", "one", ""),
            &book_saying(
                "Part",
                "Perched over a stream, one hunts by looking down. ",
                0,
                60,
            ),
        ),
    );
    lay_out(&mut runner, &commands);
    assert!(page_now(&runner).abs_diff(left) <= 1);
}

#[test]
fn a_held_page_stays_until_it_is_let_go() {
    let (mut runner, task, _) = paired();
    let commands = runner.task_outcome(
        task,
        envelope(1, true, &header("a", "one", ""), &book(0, 9)),
    );
    let (task, _) = asked(&commands).expect("asked again");
    let _ = runner.action(action_id(HOLD));
    let commands = runner.task_outcome(
        task,
        envelope(2, true, &header("b", "two", ""), &book(3, 9)),
    );
    assert_eq!(runner.app().follow.key(), "one");
    // It is held here, so it is not sent across the network a second time.
    assert!(asked(&commands)
        .expect("asked again")
        .1
        .contains("&page=a,b&"));
    let _ = runner.action(action_id(HOLD));
    assert_eq!(runner.app().follow.key(), "two");
}

#[test]
fn a_page_that_arrives_while_a_menu_is_open_waits_for_it_to_close() {
    let (mut runner, task, _) = paired();
    let commands = runner.task_outcome(
        task,
        envelope(1, true, &header("a", "one", ""), &book(0, 9)),
    );
    let (task, _) = asked(&commands).expect("asked again");
    let _ = runner.action(action_id(kobo_read::action::CONTROLS));
    let _ = runner.task_outcome(
        task,
        envelope(2, true, &header("b", "two", ""), &book(3, 9)),
    );
    assert_eq!(runner.app().follow.key(), "one");
    let _ = runner.action(kobo_sdk::ActionId::BACK);
    assert_eq!(runner.app().follow.key(), "two");
}

#[test]
fn a_menu_left_open_gives_way_to_another_page_and_not_to_the_same_one_again() {
    let (mut runner, task, _) = paired();
    let commands = runner.task_outcome(
        task,
        envelope(1, true, &header("a", "one", ""), &book(0, 9)),
    );
    let (task, _) = asked(&commands).expect("asked again");
    let _ = runner.action(action_id(kobo_read::action::CONTROLS));
    // The page that is up, come again with its pictures in it.
    let commands = runner.task_outcome(
        task,
        envelope(2, true, &header("a2", "one", ""), &book(0, 9)),
    );
    assert_eq!(
        pause(&commands),
        None,
        "the menu may stay as long as it likes"
    );
    let (task, _) = asked(&commands).expect("asked again");
    let commands = runner.task_outcome(
        task,
        envelope(3, true, &header("b", "two", ""), &book(3, 9)),
    );
    let waiting = pause(&commands).expect("the menu was touched a moment ago");
    // Touched again since, so it is in use, and is asked about once more.
    let commands = runner.task_outcome(waiting, TaskOutcome::Completed(Vec::new()));
    assert_eq!(runner.app().follow.key(), "one");
    let waiting = pause(&commands).expect("asked about again");
    runner.app_mut().touched = None;
    let _ = runner.task_outcome(waiting, TaskOutcome::Completed(Vec::new()));
    assert_eq!(runner.app().follow.key(), "two");
    assert!(!runner.app().busy(), "the menu went with its page");
}

#[test]
fn following_again_from_the_menu_goes_to_the_page_in_front_at_once() {
    let (mut runner, task, _) = paired();
    let commands = runner.task_outcome(
        task,
        envelope(1, true, &header("a", "one", ""), &book(0, 9)),
    );
    let (task, _) = asked(&commands).expect("asked again");
    let _ = runner.action(action_id(kobo_read::action::CONTROLS));
    let _ = runner.action(action_id(HOLD));
    let _ = runner.task_outcome(
        task,
        envelope(2, true, &header("b", "two", ""), &book(3, 9)),
    );
    assert_eq!(runner.app().follow.key(), "one", "it is being held");
    let _ = runner.action(action_id(HOLD));
    assert_eq!(runner.app().follow.key(), "two");
    assert!(!runner.app().busy(), "the menu went with its page");
    assert!(runner.app().giving_way.is_none(), "nothing to wait for");
}

#[test]
fn holding_and_letting_go_of_the_page_still_in_front_leaves_the_menu_open() {
    let (mut runner, task, _) = paired();
    let _ = runner.task_outcome(
        task,
        envelope(1, true, &header("a", "one", ""), &book(0, 9)),
    );
    let _ = runner.action(action_id(kobo_read::action::CONTROLS));
    let _ = runner.action(action_id(HOLD));
    let _ = runner.action(action_id(HOLD));
    assert_eq!(runner.app().follow.key(), "one");
    assert!(runner.app().busy(), "nobody closed it");
}

fn pause(commands: &[Command]) -> Option<TaskId> {
    commands.iter().find_map(|command| match command {
        Command::Spawn {
            task,
            work: Task::Sleep { .. },
        } => Some(*task),
        _ => None,
    })
}

#[test]
fn closing_everything_on_the_computer_leaves_the_page_being_read() {
    let (mut runner, task, _) = paired();
    let commands = runner.task_outcome(
        task,
        envelope(1, true, &header("a", "one", ""), &book(0, 9)),
    );
    let (task, _) = asked(&commands).expect("asked again");
    let nothing = kobo_json::ObjectBuilder::new()
        .set("seq", "2")
        .set("nothing", true)
        .build();
    let _ = runner.task_outcome(task, TaskOutcome::Completed(join(&nothing, b"")));
    assert_eq!(runner.app().view, View::Book);
}

#[test]
fn choosing_a_section_of_the_desktop_tells_the_computer_which() {
    let (mut runner, task, _) = paired();
    let grey = vec![200_u8; 1000 * 600];
    let desktop = Header {
        id: "desk".into(),
        key: "desktop".into(),
        title: "Desktop".into(),
        source: String::new(),
        kind: Kind::Desktop,
        place: String::new(),
        sections: vec![Section {
            id: "window-4".into(),
            title: "Common kingfisher".into(),
            source: "Safari".into(),
            area: [0, 500, 5_000, 9_000],
        }],
    };
    let png = kobo_image::encode_png_grey(1000, 600, &grey).expect("a picture");
    let _ = runner.task_outcome(task, envelope(1, true, &desktop, &png));
    assert_eq!(runner.app().view, View::Picture);
    let commands = runner.action(action_id("section-0"));
    let (_, wish) = told(&commands).expect("the computer is told");
    assert_eq!(
        wish,
        Wish::Read {
            page: "desk".into(),
            section: "window-4".into(),
        }
    );
}

#[test]
fn a_desktop_nobody_may_have_a_picture_of_is_a_list_to_choose_from() {
    let (mut runner, task, _) = paired();
    let section = |id: &str, title: &str| Section {
        id: id.into(),
        title: title.into(),
        source: "Firefox".into(),
        area: [0; 4],
    };
    let desktop = Header {
        id: "desk".into(),
        key: "desktop".into(),
        title: "Desktop".into(),
        kind: Kind::Desktop,
        sections: vec![section("window-4", "Herons"), section("window-5", "Terns")],
        ..Header::default()
    };
    let dot = kobo_image::encode_png_grey(1, 1, &[255]).expect("a picture");
    let _ = runner.task_outcome(task, envelope(1, true, &desktop, &dot));
    assert_eq!(runner.app().view, View::Picture);
    assert!(runner.app().picture.is_none());
    let commands = runner.action(action_id("section-1"));
    let (_, wish) = told(&commands).expect("the computer is told");
    assert!(matches!(wish, Wish::Read { section, .. } if section == "window-5"));
}

/// What the computer was last asked for, and the task that carries it.
fn told(commands: &[Command]) -> Option<(TaskId, Wish)> {
    commands.iter().rev().find_map(|command| match command {
        Command::Spawn {
            task,
            work: Task::Post { url, body, .. },
        } => {
            assert_eq!(url, &format!("https://{AT_HOME}/mirror/tap?token=abc123"));
            let wish = Wish::from_value(&kobo_json::parse(body).expect("JSON"));
            Some((*task, wish.expect("a wish")))
        }
        _ => None,
    })
}

const SURVEY: &str = "https://example.org/survey?year=2026";

/// A page with a link out of it, up on the reader, and the request that
/// waits for the next.
fn citing() -> (AppRunner<App>, TaskId) {
    let link = format!("It is in <a href=\"{SURVEY}\">the survey</a> of that year. ");
    let (mut runner, task, _) = paired();
    let page = book_saying("Paragraph", &link, 0, 1);
    let commands = runner.task_outcome(task, envelope(1, true, &header("a", "one", ""), &page));
    let (task, _) = asked(&commands).expect("asked again");
    (runner, task)
}

fn press_the_link(runner: &mut AppRunner<App>) -> Vec<Command> {
    let link = action_id(&format!("{}{SURVEY}", kobo_read::action::VISIT));
    let commands = runner.action(link);
    assert_eq!(told(&commands), None, "it says where it leads first");
    runner.action(action_id(kobo_read::action::OPEN))
}

fn owns_back(runner: &AppRunner<App>) -> bool {
    runner.app().screen().owns_back
}

/// What the page that is up says at its foot or anywhere else.
fn says(runner: &AppRunner<App>, words: &str) -> bool {
    let chrome = kobo_ui::Chrome::with_back(true);
    let layout = runner
        .app()
        .screen()
        .layout_with(&kobo_ui::CLARA_BW_METRICS, &chrome);
    let mut lines = layout.nodes.iter().flat_map(|node| &node.text_lines);
    lines.any(|line| line.contains(words))
}

#[test]
fn a_link_is_opened_on_the_computer_and_back_returns_to_the_page_it_was_in() {
    let (mut runner, task) = citing();
    assert!(!owns_back(&runner), "there is nowhere to go back to yet");
    let commands = press_the_link(&mut runner);
    let (telling, wish) = told(&commands).expect("the computer is told");
    assert_eq!(
        wish,
        Wish::Visit {
            key: "one".into(),
            address: SURVEY.into(),
        }
    );
    assert!(says(&runner, super::OPENING));
    let _ = runner.task_outcome(telling, TaskOutcome::Completed(b"{}".to_vec()));

    let survey = header("s", SURVEY, "");
    let commands = runner.task_outcome(task, envelope(2, true, &survey, &book(0, 9)));
    let (task, _) = asked(&commands).expect("asked again");
    assert_eq!(runner.app().follow.key(), SURVEY);
    assert!(owns_back(&runner));

    // The program on the computer is started again, and sends it again.
    let nothing = kobo_json::ObjectBuilder::new()
        .set("seq", "3")
        .set("nothing", true)
        .build();
    let commands = runner.task_outcome(task, TaskOutcome::Completed(join(&nothing, b"")));
    let (task, _) = asked(&commands).expect("asked again");
    let commands = runner.task_outcome(task, envelope(4, true, &survey, &book(0, 9)));
    let (task, _) = asked(&commands).expect("asked again");
    assert!(owns_back(&runner));

    // The page is back at once, before the computer has done anything.
    let commands = runner.action(kobo_sdk::ActionId::BACK);
    let (_, wish) = told(&commands).expect("the computer is told");
    assert_eq!(wish, Wish::Return { key: "one".into() });
    assert_eq!(runner.app().follow.key(), "one");
    assert!(!owns_back(&runner));

    // The pictures of the page that was left come late, and it stays left.
    let late = header("s2", SURVEY, "");
    let commands = runner.task_outcome(task, envelope(5, true, &late, &book(1, 9)));
    assert_eq!(runner.app().follow.key(), "one");
    let (task, _) = asked(&commands).expect("asked again");
    let two = header("b", "two", "");
    let _ = runner.task_outcome(task, envelope(6, true, &two, &book(2, 9)));
    assert_eq!(runner.app().follow.key(), "two");
}

#[test]
fn a_page_the_owner_went_to_on_the_computer_is_not_one_back_returns_from() {
    let (mut runner, task) = citing();
    let _ = press_the_link(&mut runner);
    let survey = header("s", SURVEY, "");
    let commands = runner.task_outcome(task, envelope(2, true, &survey, &book(0, 9)));
    let (task, _) = asked(&commands).expect("asked again");
    assert!(owns_back(&runner));
    let two = header("b", "two", "");
    let _ = runner.task_outcome(task, envelope(3, true, &two, &book(2, 9)));
    assert!(!owns_back(&runner));
}

#[test]
fn a_link_the_computer_never_heard_of_leaves_no_way_back() {
    let (mut runner, _) = citing();
    let commands = press_the_link(&mut runner);
    let (telling, _) = told(&commands).expect("the computer is told");
    let _ = runner.task_outcome(telling, TaskOutcome::Failed(TaskError::Unreachable));
    assert!(says(&runner, super::NO_ANSWER));
    assert!(!owns_back(&runner));
}

#[test]
fn a_page_with_nothing_behind_it_on_the_computer_offers_neither_links_nor_saving() {
    let (mut runner, task, _) = paired();
    let envelope = kobo_json::ObjectBuilder::new()
        .set("seq", "1")
        .set("whole", true)
        .set("page", header("a", "one", "").to_value())
        .build();
    let link = format!("It is in <a href=\"{SURVEY}\">the survey</a> of that year. ");
    let page = book_saying("Paragraph", &link, 0, 1);
    let _ = runner.task_outcome(task, TaskOutcome::Completed(join(&envelope, &page)));
    let _ = runner.action(action_id(kobo_read::action::CONTROLS));
    assert!(says(&runner, "Find"), "the menu is open");
    assert!(!says(&runner, "Save") && !says(&runner, "Links"));
}

#[test]
fn saving_asks_for_the_page_that_is_up_and_says_what_the_computer_says() {
    let (mut runner, task) = citing();
    let _ = runner.action(action_id(kobo_read::action::CONTROLS));
    assert!(says(&runner, "Save"), "the menu offers it");
    let commands = runner.action(action_id(kobo_read::action::KEEP));
    let (_, wish) = told(&commands).expect("the computer is told");
    assert_eq!(wish, Wish::Keep { key: "one".into() });
    assert!(says(&runner, super::SAVING));
    let word = "Your computer will send this page when it can.";
    let same = kobo_json::ObjectBuilder::new()
        .set("seq", "2")
        .set("same", true)
        .set("heard", true)
        .set("word", word)
        .build();
    let _ = runner.task_outcome(task, TaskOutcome::Completed(join(&same, b"")));
    assert!(says(&runner, word));
    assert_eq!(runner.app().follow.key(), "one");
}

#[test]
fn one_missed_answer_is_not_worth_a_warning_and_two_are() {
    let (mut runner, task, _) = paired();
    let commands = runner.task_outcome(task, TaskOutcome::Failed(TaskError::Unreachable));
    assert_eq!(runner.app().trouble, None);
    let pause = pause(&commands).expect("a pause before asking again");
    let commands = runner.task_outcome(pause, TaskOutcome::Completed(Vec::new()));
    let (task, _) = asked(&commands).expect("asked again");
    let _ = runner.task_outcome(task, TaskOutcome::Failed(TaskError::Unreachable));
    assert_eq!(runner.app().trouble, Some(super::Trouble::Away));
}

fn unpaired() -> AppRunner<App> {
    let mut runner = AppRunner::new(App::default());
    let _ = runner.start();
    for key in [super::READING, super::HOSTS, PAIRED] {
        let _ = runner.store_result(StoreResult::Loaded {
            key: key.into(),
            value: None,
        });
    }
    assert_eq!(runner.app().view, View::Pairing);
    runner
}

#[test]
fn a_reader_the_computer_could_not_reach_is_paired_by_typing_the_address_and_code() {
    let mut runner = unpaired();
    runner.action(action_id("enter-address"));
    runner.type_text("not an/address");
    assert_eq!(runner.app().view, View::Pairing);
    runner.action(action_id("enter-address"));
    runner.type_text("192.168.1.9");
    runner.action(action_id("enter-code"));
    runner.type_text("abc");
    assert_eq!(runner.app().view, View::Pairing);
    runner.action(action_id("enter-code"));
    let commands = runner.type_text("NEW234");
    let (_, url) = asked(&commands).expect("the computer is asked at once");
    assert!(
        url.starts_with("https://192.168.1.9:9331/mirror?token=new234&"),
        "{url}"
    );
    assert!(commands.iter().any(|command| matches!(
        command,
        Command::Store(kobo_sdk::StoreRequest::Save { key, value })
            if key == PAIRED && value == b"192.168.1.9:9331|new234"
    )));
}

#[test]
fn a_page_from_the_old_computer_does_not_replace_the_address_being_typed() {
    let (mut runner, task, _) = paired();
    runner.action(action_id(super::PAIR));
    runner.action(action_id("enter-address"));
    let page = envelope(1, true, &header("1", "a", ""), &book(0, 8));
    let _ = runner.task_outcome(task, page);
    assert_eq!(runner.app().view, View::Pairing);
    // Back out of the field and then out of the steps, to the same computer.
    let _ = runner.cancel_text();
    let commands = runner.action(kobo_sdk::ActionId::BACK);
    assert_eq!(runner.app().view, View::Waiting);
    let (_, url) = asked(&commands).expect("asked again");
    assert!(url.contains(AT_HOME) && url.contains("abc123"), "{url}");
}

#[test]
fn a_code_the_computer_no_longer_knows_leads_to_pairing_again() {
    let (mut runner, task, _) = paired();
    let _ = runner.task_outcome(task, TaskOutcome::Failed(TaskError::Unauthorized));
    assert_eq!(runner.app().view, View::Waiting);
    runner.action(action_id(super::PAIR));
    assert_eq!(runner.app().view, View::Pairing);
}

#[test]
fn the_pairing_steps_fit_the_panel_at_every_text_size() {
    use kobo_ui::{Chrome, DisplayMetrics, TextScale, CLARA_BW_METRICS};
    for text_scale in TextScale::STEPS {
        let metrics = DisplayMetrics {
            text_scale,
            ..CLARA_BW_METRICS
        };
        let mut runner = AppRunner::with_metrics(App::default(), metrics);
        let _ = runner.start();
        let _ = runner.store_result(StoreResult::Loaded {
            key: PAIRED.into(),
            value: None,
        });
        let fits = |runner: &AppRunner<App>, step: &str| {
            let errors: Vec<_> = runner
                .app()
                .screen()
                .diagnostics(&metrics, &Chrome::measuring(true))
                .issues
                .into_iter()
                .filter(|issue| issue.severity == kobo_sdk::DiagnosticSeverity::Error)
                .collect();
            assert!(errors.is_empty(), "{step} {text_scale:?}: {errors:#?}");
        };
        fits(&runner, "the address");
        runner.action(action_id("enter-address"));
        runner.type_text("not/one");
        fits(&runner, "a refused address");
        runner.action(action_id("enter-address"));
        runner.type_text("192.168.1.9");
        runner.action(action_id("enter-code"));
        runner.type_text("no");
        fits(&runner, "a refused code");
    }
}

#[test]
fn how_pages_are_read_stays_as_it_was_set_when_the_page_changes() {
    let (mut runner, task, _) = paired();
    let commands = runner.task_outcome(task, envelope(1, true, &header("1", "a", ""), &book(0, 9)));
    let (task, _) = asked(&commands).expect("asked for the next");
    runner.action(action_id(kobo_read::action::CONTROLS));
    let set = runner.action(action_id(kobo_read::action::LARGER));
    assert!(set.iter().any(|command| matches!(
        command,
        Command::Store(kobo_sdk::StoreRequest::Save { key, .. }) if key == super::READING
    )));
    let left = runner.action(action_id(kobo_read::action::LINES_RAGGED));
    assert!(left.iter().any(|command| matches!(
        command,
        Command::Store(kobo_sdk::StoreRequest::Save { key, .. }) if key == super::LINES
    )));
    runner.action(action_id(kobo_read::action::FULL_PAGE));
    runner.action(action_id(kobo_read::action::BOOK));
    let chosen = runner.app().book.memory().expect("a page").clone();
    let _ = runner.task_outcome(task, envelope(2, true, &header("2", "b", ""), &book(1, 9)));
    let now = runner.app().book.memory().expect("the next page");
    assert_eq!(runner.app().follow.id(), "2");
    assert_ne!(now.scale, kobo_ui::TextScale::default());
    assert_eq!((now.scale, now.full_page), (chosen.scale, chosen.full_page));
    assert!(!now.full_page);
    let ends = runner.app().book.line_ends();
    assert_eq!(ends, kobo_read::LineEnds::Ragged);
}

#[test]
fn a_page_passing_through_offers_nothing_that_would_go_with_it() {
    let (mut runner, task, _) = paired();
    let _ = runner.task_outcome(task, envelope(1, true, &header("1", "a", ""), &book(0, 9)));
    runner.action(action_id(kobo_read::action::CONTROLS));
    let panel = kobo_ui::CLARA_BW_METRICS;
    let layout = runner
        .app()
        .screen()
        .layout_with(&panel, &kobo_ui::Chrome::with_back(true));
    let said = format!("{layout:?}");
    assert!(said.contains("Find"), "the menu is open");
    for gone in ["Bookmark", "Mark text", "Saved"] {
        assert!(!said.contains(gone), "{gone}");
    }
}

#[test]
fn a_word_held_on_the_page_is_looked_up_and_its_meaning_shown() {
    let (mut runner, task, _) = paired();
    let _ = runner.task_outcome(task, envelope(1, true, &header("1", "a", ""), &book(0, 9)));
    // The reader has said yes to staying awake.
    for _ in 0..4 {
        runner.device_result(kobo_sdk::DeviceResult::Done);
    }
    // "Paragraph", where the first paragraph under the headline begins.
    let word = kobo_sdk::TextHit {
        context: 1,
        start: 0,
        end: 9,
    };
    let asked = runner.text_hold(action_id(kobo_read::action::MARKING), word);
    let request = asked.iter().find_map(|command| match command {
        Command::Device(request @ kobo_sdk::DeviceRequest::LookupWord { .. }) => Some(request),
        _ => None,
    });
    assert!(request.is_some(), "{asked:?}");
    let said = |runner: &AppRunner<App>| {
        let panel = kobo_ui::CLARA_BW_METRICS;
        let chrome = kobo_ui::Chrome::with_back(true);
        format!("{:?}", runner.app().screen().layout_with(&panel, &chrome))
    };
    assert!(said(&runner).contains("Looking up"));
    let entry = kobo_sdk::DictionaryEntry {
        dictionary: "Pocket English".into(),
        language: "en".into(),
        headword: "paragraph".into(),
        definition: "A part of a piece of writing.".into(),
    };
    runner.device_result(kobo_sdk::DeviceResult::Dictionary {
        word: "Paragraph".into(),
        entries: vec![entry],
    });
    let now = said(&runner);
    assert!(now.contains("A part of a piece of writing."));
    assert!(!now.contains("Highlight") && !now.contains("Add note"));
    runner.action(action_id(kobo_read::action::BOOK));
    assert!(said(&runner).contains("Paragraph number"));
}

/// A page with a picture under its title and a paragraph after it.
fn illustrated() -> Vec<u8> {
    use kobo_doc::epub::{write_publication, Page, Publication, Resource};
    let grey: Vec<u8> = (0..600 * 300)
        .map(|at| u8::try_from(at % 251).expect("a grey"))
        .collect();
    write_publication(&Publication {
        title: "The boat".into(),
        language: "en".into(),
        pages: vec![Page {
            title: "The boat".into(),
            body: "<h1>The boat</h1><p><img src=\"images/1.png\" alt=\"A boat\"/></p>\
                   <p>It came in at six, before the fog had lifted.</p>"
                .into(),
        }],
        resources: vec![Resource {
            name: "images/1.png".into(),
            media_type: "image/png".into(),
            bytes: kobo_image::encode_png_grey(600, 300, &grey).expect("a picture"),
            cover: false,
        }],
        ..Publication::default()
    })
    .expect("a page")
}

#[test]
fn a_page_with_a_picture_is_drawn_once_with_the_picture_in_it() {
    let (mut runner, task, _) = paired();
    let page = envelope(1, true, &header("boat", "boat", ""), &illustrated());
    let mut steps = runner.task_outcome(task, page).clone();
    let (mut screens, mut pictures) = (0, 0);
    while let Some(command) = steps.pop() {
        match command {
            Command::SetScreen(_) => {
                screens += 1;
                assert_eq!(pictures, 1, "drawn before its picture was there");
            }
            Command::PutPicture { .. } => pictures += 1,
            Command::Spawn {
                task,
                work: Task::Sleep { seconds: 0 },
            } => {
                // What a step asks for is done after what is already waiting.
                let next = runner.task_outcome(task, TaskOutcome::Completed(Vec::new()));
                let mut next: Vec<Command> = next.iter().rev().cloned().collect();
                next.append(&mut steps);
                steps = next;
            }
            _ => {}
        }
    }
    assert_eq!((screens, pictures), (1, 1));
    assert!(words_now(&runner).contains("It came in at six"));
}

#[test]
fn another_app_on_the_panel_stops_mirror_until_it_returns() {
    use kobo_sdk::Lifecycle;
    let (mut runner, task, _) = paired();
    let away = runner.lifecycle(Lifecycle::Background);
    assert!(away.contains(&Command::Cancel(task)));
    let late = runner.task_outcome(task, TaskOutcome::Cancelled);
    assert!(asked(&late).is_none());
    runner.suspend();
    assert!(asked(&runner.resume()).is_none());
    assert!(asked(&runner.lifecycle(Lifecycle::Foreground)).is_some());
    assert!(asked(&runner.lifecycle(Lifecycle::Foreground)).is_none());
}

#[test]
fn sleep_cancels_a_retry_without_requesting_a_page_until_wake() {
    let (mut runner, task, _) = paired();
    let commands = runner.task_outcome(task, TaskOutcome::Completed(Vec::new()));
    let retry = pause(&commands).expect("try again after an unreadable answer");
    runner.suspend();
    assert!(asked(&runner.task_outcome(retry, TaskOutcome::Cancelled)).is_none());
    assert!(asked(&runner.resume()).is_some());
}
