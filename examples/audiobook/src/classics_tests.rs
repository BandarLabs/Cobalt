//! Downloading a classic: piece by piece onto the card, over a connection
//! that may go, on a reader that may be switched off in the middle.
use super::super::Book;
use super::*;
use kobo_sdk::{AppRunner, KoboApp};

/// One small enough to send whole in a test.
const NTH: usize = 7;

fn started() -> (AppRunner<Audiobook>, Audiobook) {
    let runner = AppRunner::new(Audiobook::default());
    let mut app = Audiobook {
        library: Some(Vec::new()),
        ..Audiobook::default()
    };
    let mut context = runner.context();
    app.open_classic(&mut context, NTH);
    assert!(app.on_classic_action(&mut context, NTH, action_id(GET)));
    (runner, app)
}

fn getting(app: &Audiobook) -> &Getting {
    app.getting.as_ref().expect("a download")
}

/// Sends the piece asked for and takes every write of it.
fn send(app: &mut Audiobook, context: &mut Context, size: u32) {
    let task = getting(app).task.expect("a piece was asked for");
    let bytes = vec![7; size as usize];
    app.on_task(context, task, TaskOutcome::Completed(bytes));
    while app
        .getting
        .as_ref()
        .is_some_and(|getting| getting.writing.is_some())
    {
        let end = getting(app).at + size_of_write(getting(app));
        app.on_store(
            context,
            StoreResult::ShelfWritten {
                name: CLASSICS[NTH].file.into(),
                size: end,
            },
        );
    }
}

fn size_of_write(held: &Getting) -> u32 {
    let from = (held.written - 1) / MAX_SHELF_CHUNK * MAX_SHELF_CHUNK;
    u32::try_from(held.written - from).unwrap()
}

#[test]
fn a_book_arrives_in_pieces_and_is_then_like_any_other() {
    let (runner, mut app) = started();
    let mut context = runner.context();
    let whole = CLASSICS[NTH].bytes;
    let mut at = 0;
    while at < whole {
        assert_eq!(getting(&app).at, at);
        let size = PIECE.min(whole - at);
        // A new one each time, as nothing here says that a task has ended.
        send(&mut app, &mut runner.context(), size);
        at += size;
    }
    assert!(app.getting.is_none());
    let file = CLASSICS[NTH].file;
    assert_eq!(
        app.titles,
        [(file.to_owned(), CLASSICS[NTH].title.to_owned())]
    );
    app.library = Some(vec![Book {
        id: format!("0/Audiobooks/{file}"),
        ..Book::default()
    }]);
    assert!(app.on_classic_action(&mut context, NTH, action_id(GET)));
    assert_eq!(app.stage, Stage::Player);
}

#[test]
fn losing_the_connection_costs_a_piece_and_not_the_book() {
    let (runner, mut app) = started();
    let mut context = runner.context();
    send(&mut app, &mut context, PIECE);
    let task = getting(&app).task.expect("the next piece");
    app.on_task(&mut context, task, TaskOutcome::Failed(TaskError::Offline));
    assert!(getting(&app).trouble.is_some());
    assert!(!getting(&app).is_running());
    assert!(app.on_classic_action(&mut context, NTH, action_id(GET)));
    assert_eq!(getting(&app).at, PIECE);
    assert!(getting(&app).is_running() && getting(&app).trouble.is_none());
}

#[test]
fn a_download_is_still_there_after_a_restart() {
    let runner = AppRunner::new(Audiobook::default());
    let mut context = runner.context();
    let mut app = Audiobook {
        library: Some(Vec::new()),
        ..Audiobook::default()
    };
    let saved = format!("{}\t{PIECE}", CLASSICS[NTH].file);
    app.on_store(
        &mut context,
        StoreResult::Loaded {
            key: GETTING_KEY.into(),
            value: Some(saved.into_bytes()),
        },
    );
    assert!(getting(&app).is_for(CLASSICS[NTH].file));
    assert_eq!(getting(&app).at, PIECE);
    assert!(!getting(&app).is_running(), "it waits to be asked");
    assert_eq!(
        app.getting_says(CLASSICS[NTH].file),
        Some(("Paused, 15%".into(), 150))
    );
    // The card turns out to have less of it than that.
    assert!(app.on_classic_action(&mut context, NTH, action_id(GET)));
    let task = getting(&app).task.unwrap();
    app.on_task(&mut context, task, TaskOutcome::Completed(vec![7; 9]));
    app.on_store(&mut context, StoreResult::Denied(StoreError::Missing));
    assert_eq!(getting(&app).at, 0);
    assert!(getting(&app).is_running(), "and begins again by itself");
}

#[test]
fn an_answer_that_is_not_the_book_is_not_kept_as_one() {
    let (runner, mut app) = started();
    let mut context = runner.context();
    send(&mut app, &mut context, PIECE);
    let task = getting(&app).task.unwrap();
    let too_much = CLASSICS[NTH].bytes as usize;
    app.on_task(
        &mut context,
        task,
        TaskOutcome::Completed(vec![7; too_much]),
    );
    assert!(getting(&app).trouble.is_some());
    assert_eq!(getting(&app).at, PIECE);
}

#[test]
fn pause_preserves_the_download_until_removal_is_confirmed() {
    let (runner, mut app) = started();
    let mut context = runner.context();
    send(&mut app, &mut context, PIECE);
    assert!(app.on_classic_action(&mut context, NTH, action_id(STOP)));
    assert_eq!(getting(&app).at, PIECE);
    assert!(!getting(&app).is_running());
    app.on_action(&mut context, action_id("remove-download"));
    app.on_action(&mut context, kobo_sdk::ActionId::BACK);
    assert_eq!(getting(&app).at, PIECE);
    app.on_action(&mut context, action_id("remove-download"));
    app.on_action(&mut context, action_id("discard-download"));
    assert!(app.getting.is_none());
    // The shelf answers the write that dropped it, and nothing takes that
    // for a piece of the next one.
    assert!(app.on_classic_action(&mut context, 0, action_id(&classic_action(0))));
    assert!(app.on_classic_action(&mut context, 0, action_id(GET)));
    app.on_store(
        &mut context,
        StoreResult::ShelfWritten {
            name: CLASSICS[NTH].file.into(),
            size: 0,
        },
    );
    assert!(getting(&app).is_for(CLASSICS[0].file));
    assert_eq!(getting(&app).at, 0);
    assert!(getting(&app).is_running());
}

#[test]
fn a_download_goes_on_while_something_else_is_open() {
    let (runner, mut app) = started();
    let mut context = runner.context();
    app.on_action(&mut context, kobo_sdk::ActionId::BACK);
    assert_eq!(app.stage, Stage::Library);
    send(&mut app, &mut context, PIECE);
    assert_eq!(getting(&app).at, PIECE);
}

#[test]
fn every_one_is_fit_to_offer() {
    for classic in &CLASSICS {
        assert!(kobo_sdk::is_valid_key(classic.file), "{}", classic.file);
        assert!(
            kobo_image::decode(classic.cover).is_ok(),
            "{}",
            classic.title
        );
        assert!(classic.from.contains('/'));
    }
    assert!(kobo_sdk::is_valid_key(FREE.file));
}

#[test]
fn a_pause_during_a_card_write_keeps_the_last_acknowledged_chunk() {
    let (runner, mut app) = started();
    let mut cx = runner.context();
    let task = getting(&app).task.unwrap();
    app.on_task(
        &mut cx,
        task,
        TaskOutcome::Completed(vec![7; PIECE as usize]),
    );
    app.pause_download(&mut cx);
    let at = u32::try_from(MAX_SHELF_CHUNK).unwrap();
    app.on_store(
        &mut cx,
        StoreResult::ShelfWritten {
            name: CLASSICS[NTH].file.into(),
            size: at,
        },
    );
    assert!(!getting(&app).is_running());
    let checkpoint = cx
        .take_commands()
        .into_iter()
        .find_map(|c| match c {
            kobo_sdk::Command::Store(kobo_sdk::StoreRequest::Save { key, value })
                if key == GETTING_KEY =>
            {
                Some(value)
            }
            _ => None,
        })
        .unwrap();
    assert_eq!(read_getting(&checkpoint).unwrap().at, at);
    app.on_classic_action(&mut cx, NTH, action_id(GET));
    assert!(getting(&app).is_running());
    assert_eq!(getting(&app).at, at);
}

#[test]
fn a_refused_checkpoint_does_not_consume_a_shelf_reply() {
    let (runner, mut app) = started();
    let mut cx = runner.context();
    let task = getting(&app).task.unwrap();
    app.on_task(
        &mut cx,
        task,
        TaskOutcome::Completed(vec![4; PIECE as usize]),
    );
    let chunk = u32::try_from(MAX_SHELF_CHUNK).unwrap();
    let written = |size| StoreResult::ShelfWritten {
        name: CLASSICS[NTH].file.into(),
        size,
    };
    app.on_store(&mut cx, written(chunk));
    app.on_save(
        &mut cx,
        GETTING_KEY,
        StoreResult::Denied(StoreError::TooFull),
    );
    assert!(getting(&app).writing.is_some());
    app.on_store(&mut cx, written(chunk * 2));
    assert_eq!(getting(&app).at, chunk * 2);
    assert!(!getting(&app).is_running());
    assert!(getting(&app).trouble.is_some());
}

#[test]
fn asking_for_a_different_title_does_not_discard_a_partial_book() {
    let (runner, mut app) = started();
    let mut cx = runner.context();
    send(&mut app, &mut cx, PIECE);
    app.pause_download(&mut cx);
    app.get(&mut cx, Wanted::classic(0));
    assert!(matches!(app.removal, Some(Removal::Replace(_))));
    app.on_action(&mut cx, action_id("keep-download"));
    assert_eq!(getting(&app).at, PIECE);
    assert!(getting(&app).is_for(CLASSICS[NTH].file));
}
