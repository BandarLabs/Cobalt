//! The question about a device on the network: drawn over whatever is in
//! front, following the owner from one application to the next, and
//! answered at the desk the service waits at.

use super::text_field_tests::hosted;
use super::{
    answer_sender, ask_to_keep_awake, place_sender_question, printed_folder, shown_screen, visible,
    Hosted, Tap, COBALT_ROOT, DATA_ROOT, SENDER_ALLOW, SENDER_REFUSE,
};
use kobo_hal::touch::TouchEvent;
use kobo_ui::{ActionId, Chrome};
use kobod::callers::{Caller, Desk, Verdict};
use std::path::Path;
use std::time::{Duration, Instant};

fn desk(name: &str) -> (Desk, std::path::PathBuf) {
    let folder = std::env::temp_dir().join(format!(
        "cobalt-sender-question-{name}-{}",
        std::process::id()
    ));
    let _ignored = std::fs::remove_dir_all(&folder);
    (Desk::open(&folder.join("senders")), folder)
}

fn phone() -> Caller {
    Caller {
        address: "192.168.1.20".parse().expect("an address"),
        hardware: None,
        name: "asha".to_owned(),
    }
}

/// A phone reaches for the printer, and the desk has a question for it.
fn asked(desk: &Desk) -> kobod::callers::Question {
    let phone = phone();
    let verdict = desk.admit(
        kobod::print::SERVICE,
        &phone,
        kobod::print::QUESTION_TITLE,
        &kobod::print::question(&phone),
        Duration::ZERO,
    );
    assert_eq!(verdict, Verdict::Unanswered);
    desk.asking(Instant::now()).expect("a question")
}

/// Places `question` with `app` the only application, and in front.
fn place(app: &mut Hosted, question: &kobod::callers::Question) -> bool {
    let front = app.id;
    place_sender_question(std::slice::from_mut(app), front, Some(question))
}

fn verdict(desk: &Desk) -> Verdict {
    desk.admit(kobod::print::SERVICE, &phone(), "t", "b", Duration::ZERO)
}

/// Taps the centre of what sends `action` on the question as the panel
/// shows it, or the top left corner of the panel when `action` is `None`.
fn tap(app: &mut Hosted, desk: &Desk, action: Option<ActionId>) -> Tap {
    let drawn = visible(app).expect("the question is drawn");
    let chrome = Chrome::for_screen(&drawn, false, None);
    let screen = shown_screen(app, drawn, &chrome);
    let (x, y) = action.map_or((4, 4), |action| {
        let rect = screen
            .layout_with(&super::metrics_for(&screen), &chrome)
            .rect_of_action(action)
            .expect("the answer is drawn");
        (rect.x + rect.width / 2, rect.y + rect.height / 2)
    });
    let event = TouchEvent::Up {
        x: u32::try_from(x).expect("on the panel"),
        y: u32::try_from(y).expect("on the panel"),
    };
    answer_sender(
        app,
        event,
        Some(&screen),
        &chrome,
        kobo_ui::LandscapeTurn::Clockwise,
        desk,
    )
}

#[test]
fn the_question_says_who_is_asking_and_offers_the_two_answers() {
    let (desk, folder) = desk("words");
    let (mut app, _client, root) = hosted("books");
    let question = asked(&desk);
    assert!(place(&mut app, &question));
    let drawn = format!("{:?}", visible(&app));
    assert!(drawn.contains("Allow printing?"));
    assert!(drawn.contains(
        "asha at 192.168.1.20 wants to print to this Kobo. \
         Your answer is remembered for this sender."
    ));
    assert!(drawn.contains("\"Refuse\"") && drawn.contains("\"Allow\""));
    let _ = std::fs::remove_dir_all(root);
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn allow_lets_the_sender_in_and_takes_the_question_down() {
    let (desk, folder) = desk("allow");
    let (mut app, _client, root) = hosted("books");
    let question = asked(&desk);
    place(&mut app, &question);
    // A tap beside the buttons answers nothing.
    assert_eq!(tap(&mut app, &desk, None), Tap::Handled);
    assert!(app.asking_sender.is_some());
    assert_eq!(verdict(&desk), Verdict::Unanswered);

    assert_eq!(tap(&mut app, &desk, Some(SENDER_ALLOW)), Tap::Redraw);
    assert!(app.asking_sender.is_none());
    assert_eq!(verdict(&desk), Verdict::Allowed);
    assert!(desk.asking(Instant::now()).is_none());
    let _ = std::fs::remove_dir_all(root);
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn refuse_turns_the_sender_away() {
    let (desk, folder) = desk("refuse");
    let (mut app, _client, root) = hosted("books");
    let question = asked(&desk);
    place(&mut app, &question);
    assert_eq!(tap(&mut app, &desk, Some(SENDER_REFUSE)), Tap::Redraw);
    assert!(app.asking_sender.is_none());
    assert_eq!(verdict(&desk), Verdict::Refused);
    let _ = std::fs::remove_dir_all(root);
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn the_question_follows_the_owner_to_whatever_comes_to_the_front() {
    let (desk, folder) = desk("follows");
    let (mut books, _books_client, books_root) = hosted("books");
    let (mut launcher, _launcher_client, launcher_root) = hosted("launcher");
    books.id = 1;
    launcher.id = 2;
    let question = asked(&desk);
    let mut apps = vec![books, launcher];

    assert!(place_sender_question(&mut apps, 1, Some(&question)));
    assert!(apps[0].asking_sender.is_some() && apps[1].asking_sender.is_none());
    // Placed already: nothing on the panel changes, and nothing is redrawn.
    assert!(!place_sender_question(&mut apps, 1, Some(&question)));

    // The owner goes home with the question unanswered.
    assert!(place_sender_question(&mut apps, 2, Some(&question)));
    assert!(apps[0].asking_sender.is_none() && apps[1].asking_sender.is_some());

    // The sender gives up, or the printer is switched off.
    assert!(place_sender_question(&mut apps, 2, None));
    assert!(apps.iter().all(|app| app.asking_sender.is_none()));
    assert!(!place_sender_question(&mut apps, 2, None));
    for root in [books_root, launcher_root, folder] {
        let _ = std::fs::remove_dir_all(root);
    }
}

#[test]
fn the_question_waits_behind_one_the_owner_is_already_answering() {
    let (desk, folder) = desk("waits");
    let (mut app, _client, root) = hosted("frame");
    ask_to_keep_awake(&mut app, 1, 60);
    let question = asked(&desk);
    assert!(!place(&mut app, &question));
    assert!(app.asking_sender.is_none());
    assert!(format!("{:?}", visible(&app)).contains("Turn off auto-sleep?"));

    // Once that one is answered, this one goes up.
    app.asking_awake = None;
    assert!(place(&mut app, &question));
    assert!(format!("{:?}", visible(&app)).contains("Allow printing?"));
    let _ = std::fs::remove_dir_all(root);
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn printed_documents_are_kept_where_the_notice_and_books_look_for_them() {
    // Three places name this folder: the runtime that writes it, the notice
    // that points into it from the card's root, and the window Books reads
    // it through.
    assert_eq!(printed_folder(), Path::new(DATA_ROOT).join("printer"));
    assert!(printed_folder().starts_with(COBALT_ROOT));
    assert_eq!(kobod::print::SERVICE, "printer");
}
