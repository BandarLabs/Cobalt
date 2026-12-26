//! The screens, driven as a reader drives them.

use super::*;
use kobo_sdk::{AppRunner, Command, StoreError, StoreRequest, TextScale, CLARA_BW_METRICS};

fn panels() -> Vec<DisplayMetrics> {
    [
        TextScale::Default,
        TextScale::ExtraLarge,
        TextScale::Largest,
    ]
    .into_iter()
    .flat_map(|scale| {
        [
            DisplayMetrics {
                text_scale: scale,
                ..CLARA_BW_METRICS
            },
            DisplayMetrics::for_panel(758, 1024, 212, scale),
        ]
    })
    .collect()
}

fn loaded(value: Option<&[u8]>) -> StoreResult {
    StoreResult::Loaded {
        key: PLACE.into(),
        value: value.map(<[u8]>::to_vec),
    }
}

/// The application as it stands once its record has been read.
fn opened(record: Option<&[u8]>) -> AppRunner<Euclid> {
    let mut runner = AppRunner::with_metrics(Euclid::default(), CLARA_BW_METRICS);
    runner.start();
    runner.store_result(loaded(record));
    runner
}

fn saved(commands: &[Command]) -> Option<Saved> {
    commands.iter().rev().find_map(|command| match command {
        Command::Store(StoreRequest::Save { value, .. }) => Some(Saved::decode(value)),
        _ => None,
    })
}

fn screen(commands: &[Command]) -> Option<&Screen> {
    commands.iter().rev().find_map(|command| match command {
        Command::SetScreen(screen) => Some(screen),
        _ => None,
    })
}

fn number(book: u16, at: u16) -> Number {
    Number { book, at }
}

fn reading(app: &Euclid) -> Option<(Number, usize)> {
    match app.view {
        View::Read {
            proposition, step, ..
        } => Some((app.elements.propositions[proposition].number, step)),
        _ => None,
    }
}

#[test]
fn every_page_of_every_proposition_fits_under_its_figure() {
    for metrics in panels() {
        let runner = AppRunner::with_metrics(Euclid::default(), metrics);
        let context = runner.context();
        let mut app = Euclid::default();
        let (mm, wide, tall) = figure_box(&metrics);
        let picture = TilePicture::new(PictureHandle::typeset(1), wide, tall);
        for proposition in 0..app.elements.propositions.len() {
            let pages = app.measure(&context, proposition).to_vec();
            let steps = app.elements.propositions[proposition].steps.len();
            assert_eq!(pages.last().map(|page| page.item), Some(steps - 1));
            for (at, piece) in pages.iter().enumerate() {
                let place = (at, pages.len());
                let screen =
                    app.step_screen(proposition, *piece, place, Some((picture, mm)), false);
                assert!(
                    fits(&metrics, &screen),
                    "{metrics:?} {proposition} {piece:?}"
                );
            }
        }
    }
}

#[test]
fn at_the_usual_size_almost_every_step_is_whole_on_one_page() {
    let runner = AppRunner::with_metrics(Euclid::default(), CLARA_BW_METRICS);
    let context = runner.context();
    let mut app = Euclid::default();
    let (mut pages, mut steps) = (0, 0);
    for proposition in 0..app.elements.propositions.len() {
        pages += app.measure(&context, proposition).len();
        steps += app.elements.propositions[proposition].steps.len();
    }
    assert!(
        pages * 100 <= steps * 115,
        "{pages} pages for {steps} steps"
    );
}

#[test]
fn every_page_of_the_lists_and_the_definitions_fits() {
    for metrics in panels() {
        let runner = AppRunner::with_metrics(Euclid::default(), metrics);
        let context = runner.context();
        let mut app = Euclid::default();
        for store in [Store::Ready, Store::Unsaved] {
            app.store = store;
            for book in 1..=4 {
                let pages = app.contents_pages(&context, book);
                let listed = pages.iter().map(Vec::len).sum::<usize>();
                assert_eq!(listed, app.in_book(book).len());
                for (at, rows) in pages.iter().enumerate() {
                    let screen = app.contents_screen(&metrics, book, rows, (at, pages.len()));
                    assert!(fits(&metrics, &screen), "{metrics:?} Book {book} page {at}");
                    let tabs = &screen.nav_bar.as_ref().unwrap().destinations;
                    let labels = tabs.iter().map(|tab| tab.label.as_str());
                    assert!(metrics.nav_labels_fit(&labels.collect::<Vec<_>>()));
                }
            }
            for group in 0..FRONT.len() {
                let entries = app.entries(group);
                let pages = app.front_pages(&context, group);
                for (at, pieces) in pages.iter().enumerate() {
                    let screen = app.front_screen(group, &entries, pieces, (at, pages.len()));
                    assert!(fits(&metrics, &screen), "{metrics:?} group {group}");
                }
            }
            let pages = app.groups_pages(&metrics);
            assert_eq!(pages.last().unwrap().end, FRONT.len());
            for (at, groups) in pages.iter().enumerate() {
                let screen = app.groups_screen(groups.clone(), (at, pages.len()));
                assert!(fits(&metrics, &screen), "{metrics:?} {groups:?}");
            }
        }
        for used_by in [false, true] {
            let pages = app.related_pages(&context, 46, used_by);
            for (at, rows) in pages.iter().enumerate() {
                let screen = app.related_screen(46, used_by, rows, (at, pages.len()));
                assert!(fits(&metrics, &screen), "{metrics:?} used by {used_by}");
            }
        }
        assert!(fits(&metrics, &app.related_screen(0, false, &[], (0, 0))));
    }
}

#[test]
fn the_figure_is_handed_over_at_the_size_it_is_drawn() {
    let mut runner = opened(None);
    let commands = runner.action(action_id("open-1.5"));
    let picture = commands.iter().find_map(|command| match command {
        Command::PutPicture {
            width,
            height,
            pixels,
            ..
        } => Some((*width, *height, pixels.len())),
        _ => None,
    });
    let (_, wide, tall) = figure_box(&CLARA_BW_METRICS);
    let (width, height, bytes) = picture.expect("a proposition has a figure");
    assert_eq!((width, height), (wide, tall));
    assert_eq!(bytes, (wide * tall) as usize);
}

#[test]
fn turning_pages_walks_the_steps_and_goes_on_to_the_next_proposition() {
    let mut runner = opened(None);
    runner.action(action_id("open-1.1"));
    let pages = {
        let context = runner.context();
        runner.app_mut().measure(&context, 0).len()
    };
    for _ in 1..pages {
        assert_eq!(reading(runner.app()).unwrap().0, number(1, 1));
        runner.page_turn(true);
    }
    assert!(runner.app().read.contains(&number(1, 1)));
    runner.page_turn(true);
    assert_eq!(reading(runner.app()), Some((number(1, 2), 0)));
    runner.page_turn(false);
    assert_eq!(reading(runner.app()).unwrap().0, number(1, 1));
}

#[test]
fn there_is_nothing_before_the_first_proposition_or_after_the_last() {
    let mut runner = opened(Some(b"at 1.1 0\n"));
    runner.page_turn(false);
    assert_eq!(reading(runner.app()), Some((number(1, 1), 0)));
    let mut runner = opened(Some(b"at 4.16 99\n"));
    for _ in 0..5 {
        runner.page_turn(true);
    }
    assert_eq!(reading(runner.app()).unwrap().0, number(4, 16));
}

#[test]
fn a_citation_opens_the_earlier_proposition_and_back_returns_to_the_step() {
    let mut runner = opened(None);
    runner.action(action_id("open-1.2"));
    runner.page_turn(true);
    let step = reading(runner.app());
    runner.action(action_id("cite-1.1"));
    assert_eq!(reading(runner.app()), Some((number(1, 1), 0)));
    runner.action(ActionId::BACK);
    assert_eq!(reading(runner.app()), step);
    runner.action(ActionId::BACK);
    assert!(matches!(
        runner.app().view,
        View::Contents { book: 1, first: 1 }
    ));
}

#[test]
fn a_cited_axiom_is_laid_over_the_figure_and_closes_again() {
    let mut runner = opened(None);
    runner.action(action_id("open-1.1"));
    runner.page_turn(true);
    let step = reading(runner.app());
    let commands = runner.action(action_id("cite-p1"));
    let screen = screen(&commands).expect("the page is drawn again");
    assert!(screen.overlay.is_some());
    runner.action(ActionId::BACK);
    assert_eq!(runner.app().note, None);
    assert_eq!(reading(runner.app()), step);
}

#[test]
fn a_definition_too_long_to_lay_over_the_page_opens_where_it_is_printed() {
    let metrics = DisplayMetrics {
        text_scale: TextScale::ExtraLarge,
        ..CLARA_BW_METRICS
    };
    let runner = AppRunner::with_metrics(Euclid::default(), metrics);
    let context = runner.context();
    let app = Euclid::default();
    for (key, _) in &app.elements.front {
        let Some(View::Front { group, page }) = app.front_with(&context, key) else {
            panic!("{key} is on no page");
        };
        let pages = app.front_pages(&context, group);
        let entries = app.entries(group);
        assert!(pages[page]
            .iter()
            .any(|piece| entries[piece.item].0 == *key));
    }
}

#[test]
fn the_place_is_saved_on_every_page_and_reopening_returns_to_it() {
    let mut runner = opened(None);
    runner.action(action_id("open-3.20"));
    let commands = runner.page_turn(true);
    let record = saved(&commands).expect("turning a page saves the place");
    assert_eq!(record.at, Some((number(3, 20), 1)));
    let again = opened(Some(&record.encode()));
    assert_eq!(reading(again.app()), Some((number(3, 20), 1)));
}

#[test]
fn the_list_reopens_at_the_book_that_was_showing() {
    let mut runner = opened(None);
    let commands = runner.action(action_id("book-3"));
    let record = saved(&commands).expect("choosing a book saves the place");
    let again = opened(Some(&record.encode()));
    assert!(matches!(again.app().view, View::Contents { book: 3, .. }));
}

#[test]
fn a_record_that_cannot_be_read_is_never_written_over() {
    let mut runner = AppRunner::with_metrics(Euclid::default(), CLARA_BW_METRICS);
    runner.start();
    runner.store_result(StoreResult::Denied(StoreError::Unwritable));
    assert!(runner.app().banner().is_some());
    let commands = runner.action(action_id("open-1.3"));
    assert_eq!(saved(&commands), None);
    runner.action(action_id("retry-load"));
    runner.store_result(loaded(Some(b"read 1.1\n")));
    assert!(runner.app().banner().is_none());
    assert!(runner.app().read.contains(&number(1, 1)));
}

#[test]
fn a_save_that_fails_says_so_until_it_is_tried_again() {
    let mut runner = opened(None);
    runner.action(action_id("open-1.3"));
    runner.store_result(StoreResult::Denied(StoreError::Unwritable));
    assert_eq!(runner.app().store, Store::Unsaved);
    let commands = runner.action(action_id("retry-save"));
    assert!(saved(&commands).is_some());
    runner.store_result(StoreResult::Saved { key: PLACE.into() });
    assert!(runner.app().banner().is_none());
}

#[test]
fn a_proposition_can_be_marked_by_hand_either_way() {
    let mut runner = opened(None);
    runner.action(action_id("open-1.47"));
    runner.action(action_id("more"));
    runner.action(action_id("mark-read"));
    assert!(runner.app().read.contains(&number(1, 47)));
    runner.action(action_id("more"));
    runner.action(action_id("mark-unread"));
    assert!(!runner.app().read.contains(&number(1, 47)));
}
