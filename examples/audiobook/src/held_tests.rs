//! The menu that holding a book brings up, and what it may delete.
use super::super::{Book, Place};
use super::*;
use kobo_sdk::{AppRunner, Command, StoreRequest};

const DOWNLOADED: &str = "0/Audiobooks/the-velveteen-rabbit.m4b";
const COPIED: &str = "0/Audiobooks/My Own Recording.m4b";

fn library() -> Audiobook {
    let book = |id: &str| Book {
        id: id.to_owned(),
        title: "A book".to_owned(),
        bytes: 14_000_000,
        ..Book::default()
    };
    let whole = |x, action: ActionId| PictureLink {
        action,
        x,
        y: 0,
        width: 100,
        height: 100,
    };
    let mut app = Audiobook {
        library: Some(vec![book(DOWNLOADED), book(COPIED)]),
        pages: vec![vec![0, 1]],
        places: vec![Place {
            id: DOWNLOADED.to_owned(),
            position_ms: 60_000,
            duration_ms: 600_000,
            ..Place::default()
        }],
        ..Audiobook::default()
    };
    app.held.links = vec![
        whole(0, action_id(&play_action(0))),
        whole(100, action_id(&play_action(1))),
        whole(200, action_id(&classic_action(0))),
    ];
    app
}

fn hold(x: u32) -> ActionId {
    ActionId(0x6c00_0000 | (x << 12) | 50)
}

fn menu(app: &Audiobook) -> String {
    format!(
        "{:?}",
        app.under_held(ScreenBuilder::new("audiobook-library"))
            .build()
    )
}

fn shelf_removals(context: &mut Context) -> Vec<String> {
    context
        .take_commands()
        .into_iter()
        .filter_map(|command| match command {
            Command::Store(StoreRequest::ShelfRemove { name }) => Some(name),
            _ => None,
        })
        .collect()
}

#[test]
fn a_book_is_deleted_only_once_that_has_been_agreed_to() {
    let runner = AppRunner::new(Audiobook::default());
    let mut app = library();
    let mut context = runner.context();
    assert!(app.held_action(&mut context, hold(50)));
    assert!(menu(&app).contains("Play from the beginning"));
    assert!(app.held_action(&mut context, action_id(DELETE)));
    assert!(menu(&app).contains("This cannot be undone."));
    assert!(app.held_action(&mut context, action_id(KEEP)));
    assert_eq!(shelf_removals(&mut context), Vec::<String>::new());
    let mut context = runner.context();
    app.held_action(&mut context, hold(50));
    app.held_action(&mut context, action_id(DELETE));
    app.held_action(&mut context, action_id(CONFIRM));
    assert_eq!(shelf_removals(&mut context), ["the-velveteen-rabbit.m4b"]);
}

#[test]
fn a_book_this_application_cannot_delete_is_not_offered_for_deletion() {
    let runner = AppRunner::new(Audiobook::default());
    let mut app = library();
    app.held_action(&mut runner.context(), hold(150));
    let menu = menu(&app);
    assert!(menu.contains("Play") && !menu.contains("Delete"));
    assert_eq!(on_our_shelf(COPIED), None);
    assert_eq!(on_our_shelf("1/Audiobooks/the-velveteen-rabbit.m4b"), None);
    assert_eq!(on_our_shelf("0/Audiobooks/box/part.m4b"), None);
    assert_eq!(on_our_shelf("shelf:a-topic.mp3z"), Some("a-topic.mp3z"));
}

#[test]
fn a_classic_that_is_not_here_can_be_downloaded_or_read_about() {
    let runner = AppRunner::new(Audiobook::default());
    let mut app = library();
    app.held_action(&mut runner.context(), hold(250));
    assert!(menu(&app).contains("Download, "));
    app.held_action(&mut runner.context(), action_id(ABOUT));
    assert_eq!(app.stage, Stage::Classic(0));
    assert!(app.getting.is_none());
}

#[test]
fn starting_again_moves_the_place_to_the_beginning() {
    let runner = AppRunner::new(Audiobook::default());
    let mut app = library();
    app.held_action(&mut runner.context(), hold(50));
    app.held_action(&mut runner.context(), action_id(OVER));
    assert_eq!(app.stage, Stage::Player);
    assert_eq!(app.places[0].position_ms, 0);
}

#[test]
fn a_menu_goes_away_with_the_book_it_was_about() {
    let runner = AppRunner::new(Audiobook::default());
    let mut app = library();
    app.held_action(&mut runner.context(), hold(50));
    app.listed(&runner.context(), &[], false);
    assert!(app.held.id.is_none());
}
