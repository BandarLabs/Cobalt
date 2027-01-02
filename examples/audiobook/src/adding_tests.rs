//! Adding an audiobook: from the plus sign to a search, a book it found, and
//! that book on its way, by the taps an owner makes.
use super::super::classics::{classic_action, shelf_id, CLASSICS, GETTING_KEY};
use super::super::{classics, Book, NEW};
use super::*;
use kobo_sdk::keyboard::testing::type_text;
use kobo_sdk::{
    AppRunner, Command, DisplayMetrics, KoboApp, StoreRequest, StoreResult, CLARA_BW_METRICS,
};

const FOUND: &str = r#"{"response":{"numFound":3,"start":0,"docs":[
{"creator":"Jane Austen","identifier":"pride_and_prejudice_librivox","runtime":"13:06:44","title":"Pride and Prejudice"},
{"creator":"Margery Williams","identifier":"velveteen_rabbit_librivox","runtime":"28:50","title":"The Velveteen Rabbit"},
{"creator":"Jane Austen","identifier":"love_freindship_cs_librivox","runtime":"1:09:44","title":"Love and Freindship"}]}}"#;
const NONE: &str = r#"{"response":{"numFound":0,"start":0,"docs":[]}}"#;
const WHOLE: &str = r#"{"result":[
{"name":"Love_Freindship_1005.jpg","format":"JPEG","size":"90000"},
{"name":"LoveAndFreindship_librivox.m4b","format":"Audiobook","size":"3000000"}]}"#;
const PARTS: &str = r#"{"result":[
{"name":"PrideAndPrejudicePart1_librivox.m4b","format":"Audiobook","size":"183832053"},
{"name":"PrideAndPrejudicePart2_librivox.m4b","format":"Audiobook","size":"217733470"}]}"#;

fn panels() -> Vec<DisplayMetrics> {
    [
        (1072, 1448, 300),
        (758, 1024, 212),
        (1264, 1680, 300),
        (1404, 1872, 227),
        (1404, 1872, 300),
    ]
    .into_iter()
    .map(|(width, height, dots)| {
        DisplayMetrics::for_panel(width, height, dots, CLARA_BW_METRICS.text_scale)
    })
    .collect()
}

fn started(metrics: DisplayMetrics) -> (Context, Audiobook) {
    let context = AppRunner::with_metrics(Audiobook::default(), metrics).context();
    let mut app = Audiobook::default();
    app.shelf.drawn_in_tests = true;
    app.listed(&context, &[], false);
    (context, app)
}

fn tap(app: &mut Audiobook, context: &mut Context, name: &str) {
    app.on_action(context, action_id(name));
}

fn answer(app: &mut Audiobook, context: &mut Context, task: Option<TaskId>, said: &str) {
    let task = task.expect("something was asked for");
    app.on_task(
        context,
        task,
        TaskOutcome::Completed(said.as_bytes().to_vec()),
    );
}

/// The addresses asked for since this was last called.
fn asked(context: &mut Context) -> Vec<String> {
    context
        .take_commands()
        .into_iter()
        .filter_map(|command| match command {
            Command::Spawn {
                work: Task::Fetch { url, .. },
                ..
            } => Some(url),
            _ => None,
        })
        .collect()
}

/// Types a search on the page for adding books and has it answered.
fn searched(metrics: DisplayMetrics, said: &str) -> (Context, Audiobook) {
    let (mut context, mut app) = started(metrics);
    tap(&mut app, &mut context, NEW);
    tap(&mut app, &mut context, FIELD);
    assert!(app.adding.entry.is_open(), "the field raised no keyboard");
    type_text(&mut app, &mut context, "austen");
    assert_eq!(app.stage, Stage::Results);
    let task = app.adding.search;
    answer(&mut app, &mut context, task, said);
    (context, app)
}

fn open(app: &Audiobook) -> &Open {
    app.adding.open.as_ref().expect("the page of a book")
}

/// What a tap in the middle of each thing on the screen that is up does.
fn answers(app: &mut Audiobook, context: &mut Context) -> Vec<ActionId> {
    let screen = app
        .drawn_adding(context)
        .or_else(|| app.drawn_classic(context))
        .expect("a drawn page");
    let layout = screen.layout_with(&context.metrics(), &kobo_sdk::Chrome::measuring(true));
    layout
        .nodes
        .iter()
        .filter_map(|node| {
            let at = node.rect;
            layout.hit_test(at.x + at.width / 2, at.y + at.height / 2)
        })
        .collect()
}

#[test]
fn the_plus_sign_leads_to_free_books_with_the_studio_one_step_further() {
    let (mut context, mut app) = started(CLARA_BW_METRICS);
    tap(&mut app, &mut context, NEW);
    assert_eq!(app.stage, Stage::Add);
    let found = answers(&mut app, &mut context);
    assert!(found.contains(&action_id(FIELD)));
    let studio = action_id(super::super::COMPOSE);
    assert!(found.contains(&studio));
    assert!(!format!("{:?}", app.library_screen(None)).contains("Studio"));
    let laid_out = format!(
        "{:?}{:?}",
        app.library_screen(None),
        app.adding_screen(&context)
    );
    assert!(!laid_out.contains("Create"), "{laid_out}");
    app.on_action(&mut context, ActionId::BACK);
    assert_eq!(app.stage, Stage::Library);
}

#[test]
fn every_classic_that_is_not_here_can_be_got_from_the_page_for_adding_books() {
    for metrics in panels() {
        let (mut context, mut app) = started(metrics);
        app.library = Some(vec![Book {
            id: shelf_id(CLASSICS[2].file),
            ..Book::default()
        }]);
        tap(&mut app, &mut context, NEW);
        let mut found = Vec::new();
        for _ in 0..app.pages_here(&context) {
            found.extend(answers(&mut app, &mut context));
            tap(&mut app, &mut context, NEXT);
        }
        for nth in 0..CLASSICS.len() {
            let here = nth == 2;
            let row = action_id(&classic_action(nth));
            assert_eq!(found.contains(&row), !here, "{nth} on {metrics:?}");
            let get = action_id(&classics::get_action(nth));
            assert_eq!(found.contains(&get), !here, "{nth} on {metrics:?}");
        }
    }
}

#[test]
fn back_from_a_classic_leads_to_the_page_it_was_opened_from() {
    let (mut context, mut app) = started(CLARA_BW_METRICS);
    tap(&mut app, &mut context, NEW);
    tap(&mut app, &mut context, &classic_action(0));
    assert_eq!(app.stage, Stage::Classic(0));
    // Another from the foot of that one is still in the same list.
    tap(&mut app, &mut context, &classic_action(1));
    app.on_action(&mut context, ActionId::BACK);
    assert_eq!(app.stage, Stage::Add);
    app.on_action(&mut context, ActionId::BACK);
    tap(&mut app, &mut context, &classic_action(0));
    app.on_action(&mut context, ActionId::BACK);
    assert_eq!(app.stage, Stage::Library);
}

#[test]
fn a_search_lists_what_it_found_and_back_leads_out_the_way_in() {
    for metrics in panels() {
        let (mut context, mut app) = searched(metrics, FOUND);
        let found = answers(&mut app, &mut context);
        for nth in 0..3 {
            assert!(found.contains(&action_id(&hit_action(nth))), "{metrics:?}");
        }
        assert!(app.instead_of_hits().is_none());
        app.on_action(&mut context, ActionId::BACK);
        assert_eq!(app.stage, Stage::Add);
        app.on_action(&mut context, ActionId::BACK);
        assert_eq!(app.stage, Stage::Library);
    }
}

#[test]
fn a_long_list_turns_like_pages_and_every_book_of_it_is_on_one() {
    let docs: Vec<String> = (0..60)
        .map(|nth| {
            format!(
                r#"{{"identifier":"book_{nth}","title":"{nth} Twenty Thousand Leagues Under the Seas: An Underwater Tour","creator":"Jules Verne","runtime":"15:02:16"}}"#
            )
        })
        .collect();
    let said = format!(
        r#"{{"response":{{"numFound":197,"docs":[{}]}}}}"#,
        docs.join(",")
    );
    for metrics in panels() {
        let (mut context, mut app) = searched(metrics, &said);
        let pages = app.pages_here(&context);
        assert!(pages > 3, "{pages}");
        let mut found = Vec::new();
        for page in 0..pages {
            assert_eq!(app.adding.page, page);
            found.extend(answers(&mut app, &mut context));
            tap(&mut app, &mut context, NEXT);
        }
        assert_eq!(
            app.adding.page,
            pages - 1,
            "there is nothing after the last"
        );
        for nth in 0..60 {
            assert!(found.contains(&action_id(&hit_action(nth))), "{nth}");
        }
        let head = app.found_head(app.adding.found.as_ref().unwrap());
        assert_eq!(head, "The 60 most downloaded of 197");
        // A book opened from the last page comes back to it.
        tap(&mut app, &mut context, &hit_action(59));
        assert_eq!(app.stage, Stage::Found);
        app.on_action(&mut context, ActionId::BACK);
        assert_eq!((app.stage, app.adding.page), (Stage::Results, pages - 1));
    }
}

#[test]
fn a_word_with_a_letter_wrong_is_looked_for_once_more_and_the_page_says_so() {
    let (mut context, mut app) = searched(CLARA_BW_METRICS, NONE);
    let urls = asked(&mut context);
    assert_eq!(urls.len(), 2, "{urls:?}");
    assert!(urls[1].contains("austen~1"), "{urls:?}");
    assert_eq!(
        app.instead_of_hits().map(|said| said.words),
        Some("Searching LibriVox.".into())
    );
    let task = app.adding.search;
    answer(&mut app, &mut context, task, FOUND);
    let head = app.found_head(app.adding.found.as_ref().unwrap());
    assert_eq!(head, "Nothing matches exactly. These are close.");

    let (mut context, mut app) = searched(CLARA_BW_METRICS, NONE);
    let task = app.adding.search;
    answer(&mut app, &mut context, task, NONE);
    assert!(app.adding.search.is_none(), "twice is enough");
    let said = app.instead_of_hits().expect("a line").words;
    assert_eq!(
        said,
        "LibriVox has nothing with “austen” in its title or author."
    );
}

#[test]
fn a_search_that_fails_says_why_and_can_be_tried_again() {
    for (error, says) in [
        (TaskError::Offline, "Join Wi-Fi"),
        (TaskError::Unreachable, "did not answer"),
    ] {
        let (mut context, mut app) = started(CLARA_BW_METRICS);
        tap(&mut app, &mut context, NEW);
        tap(&mut app, &mut context, FIELD);
        type_text(&mut app, &mut context, "austen");
        let task = app.adding.search.expect("a search");
        app.on_task(&mut context, task, TaskOutcome::Failed(error));
        let said = app.instead_of_hits().expect("a line");
        assert!(said.matters && said.words.contains(says), "{said:?}");
        assert!(answers(&mut app, &mut context).contains(&action_id(AGAIN)));
        tap(&mut app, &mut context, AGAIN);
        let task = app.adding.search;
        answer(&mut app, &mut context, task, FOUND);
        assert!(!answers(&mut app, &mut context).contains(&action_id(AGAIN)));
    }
    // A page of words where the list would be is a failure and not an answer.
    let (_, app) = searched(CLARA_BW_METRICS, "<html>Busy</html>");
    assert!(app.adding.trouble.is_some());
}

#[test]
fn what_was_typed_is_there_to_be_put_right() {
    let (mut context, mut app) = searched(CLARA_BW_METRICS, FOUND);
    tap(&mut app, &mut context, FIELD);
    assert_eq!(app.adding.entry.text(), "austen");
    app.on_action(&mut context, ActionId::BACK);
    assert_eq!(
        app.stage,
        Stage::Results,
        "the keyboard goes and the list stays"
    );
    assert!(app.adding.found.is_some());
}

#[test]
fn a_book_that_was_found_is_fetched_as_a_classic_is_and_is_then_like_any_other() {
    let (mut context, mut app) = searched(CLARA_BW_METRICS, FOUND);
    asked(&mut context);
    tap(&mut app, &mut context, &hit_action(2));
    assert_eq!(app.stage, Stage::Found);
    assert!(!answers(&mut app, &mut context).contains(&action_id(GET)));
    let task = open(&app).asked.files;
    answer(&mut app, &mut context, task, WHOLE);
    assert!(answers(&mut app, &mut context).contains(&action_id(GET)));
    let task = open(&app).asked.about;
    answer(
        &mut app,
        &mut context,
        task,
        r#"{"result":"Read by Cori Samuel."}"#,
    );
    assert_eq!(open(&app).read(), "Read by Cori Samuel, 1 h 09 min");
    let parts = app.parts();
    assert_eq!(app.found_says(&parts).as_deref(), Some("Download, 2 MB"));
    // On the reader each answer frees its place among the few there are.
    let (mut context, _) = started(CLARA_BW_METRICS);
    tap(&mut app, &mut context, GET);
    assert_eq!(
        asked(&mut context),
        ["https://archive.org/download/love_freindship_cs_librivox/LoveAndFreindship_librivox.m4b"]
    );
    let file = parts[0].file.clone();
    assert!(kobo_sdk::is_valid_key(&file), "{file}");
    assert!(file.starts_with("love-and-freindship-"), "{file}");
    assert!(answers(&mut app, &mut context).contains(&action_id(STOP)));

    // It is on the first page of the library while it comes.
    app.on_action(&mut context, ActionId::BACK);
    app.on_action(&mut context, ActionId::BACK);
    app.on_action(&mut context, ActionId::BACK);
    assert_eq!(app.stage, Stage::Library);
    assert_eq!(app.offered()[1], Offer::Fetching);
    let row = app.offer_entry(Offer::Fetching);
    assert!(matches!(row.get, Get::Coming), "{row:?}");

    // All of it in two pieces, each written as it comes.
    let whole = 3_000_000;
    let mut at = 0;
    while app.getting.is_some() {
        let task = app.getting.as_ref().and_then(classics::Getting::task);
        let size = (whole - at).min(2 * 1024 * 1024);
        app.on_task(
            &mut context,
            task.expect("a piece"),
            TaskOutcome::Completed(vec![7; size as usize]),
        );
        let until = at + size;
        while at < until {
            at = (at + 256 * 1024).min(until);
            let name = file.clone();
            app.on_store(&mut context, StoreResult::ShelfWritten { name, size: at });
        }
    }
    let entry = kobo_sdk::AudioEntry {
        // Wherever the runtime says it is, its name is what it is known by.
        id: format!("1/{file}"),
        title: file.trim_end_matches(".m4b").to_owned(),
        kind: 2,
        parts: 1,
        bytes: u64::from(whole),
    };
    app.listed(&context, &[entry], false);
    let book = app.library.as_ref().unwrap()[0].clone();
    assert_eq!(app.title_of(&book), "Love and Freindship");
    assert_eq!(app.author_of(&book.id), "Jane Austen");
    assert_eq!(app.where_in(&book.id), Some((0, 69 * 60_000)));
}

#[test]
fn a_classic_that_a_search_finds_opens_the_page_it_has() {
    let (mut context, mut app) = searched(CLARA_BW_METRICS, FOUND);
    tap(&mut app, &mut context, &hit_action(1));
    assert_eq!(app.stage, Stage::Classic(7));
    app.on_action(&mut context, ActionId::BACK);
    assert_eq!(app.stage, Stage::Results);
}

#[test]
fn a_book_in_parts_is_got_a_part_at_a_time() {
    for metrics in panels() {
        let (mut context, mut app) = searched(metrics, FOUND);
        tap(&mut app, &mut context, &hit_action(0));
        let task = open(&app).asked.files;
        answer(&mut app, &mut context, task, PARTS);
        let parts = app.parts();
        assert_eq!(
            app.found_says(&parts).as_deref(),
            Some("Download part 1, 175 MB")
        );
        let found = answers(&mut app, &mut context);
        for nth in 0..2 {
            assert!(found.contains(&action_id(&part_action(nth))), "{metrics:?}");
        }
        // The second first, which the first then does not take the place of.
        tap(&mut app, &mut context, &part_action(1));
        assert!(app.getting.as_ref().unwrap().is_for(&parts[1].file));
        tap(&mut app, &mut context, &part_action(0));
        assert!(app.getting.as_ref().unwrap().is_for(&parts[1].file));
        assert_eq!(app.found_says(&parts).as_deref(), Some(STOPS));
        assert_eq!(parts[1].name(), "Pride and Prejudice, part 2 of 2");
        // Once that is here, the button is about the one that is not.
        app.getting = None;
        app.library = Some(vec![Book {
            id: shelf_id(&parts[1].file),
            ..Book::default()
        }]);
        assert_eq!(
            app.found_says(&parts).as_deref(),
            Some("Download part 1, 175 MB")
        );
        tap(&mut app, &mut context, &part_action(1));
        assert_eq!(app.stage, Stage::Player, "one that is here is played");
    }
}

#[test]
fn a_book_with_no_whole_file_says_so_and_has_no_button() {
    let (mut context, mut app) = searched(CLARA_BW_METRICS, FOUND);
    tap(&mut app, &mut context, &hit_action(2));
    let task = open(&app).asked.files;
    let chapters = r#"{"result":[{"name":"love_01_64kb.mp3","format":"64Kbps MP3","size":"9"}]}"#;
    answer(&mut app, &mut context, task, chapters);
    assert!(app.found_says(&app.parts()).is_none());
    let said = app.found_said(&app.parts()).expect("a line").words;
    assert!(said.contains("separate chapters"), "{said}");
}

#[test]
fn a_book_whose_files_did_not_come_is_asked_about_again() {
    let (mut context, mut app) = searched(CLARA_BW_METRICS, FOUND);
    tap(&mut app, &mut context, &hit_action(2));
    let task = open(&app).asked.files.unwrap();
    app.on_task(&mut context, task, TaskOutcome::Failed(TaskError::Offline));
    assert_eq!(app.found_says(&app.parts()).as_deref(), Some("Try again"));
    tap(&mut app, &mut context, GET);
    let task = open(&app).asked.files;
    answer(&mut app, &mut context, task, WHOLE);
    assert!(app
        .found_says(&app.parts())
        .is_some_and(|says| says.starts_with("Download")));
}

#[test]
fn a_found_book_is_carried_on_with_after_a_restart_even_with_no_answer_about_it() {
    let (mut context, mut app) = searched(CLARA_BW_METRICS, FOUND);
    tap(&mut app, &mut context, &hit_action(0));
    let task = open(&app).asked.files;
    answer(&mut app, &mut context, task, PARTS);
    let part = app.parts()[1].clone();
    tap(&mut app, &mut context, &part_action(1));
    // As it is written down once the first piece is on the card.
    let _ = context.take_commands();
    let task = app.getting.as_ref().and_then(classics::Getting::task);
    app.on_task(
        &mut context,
        task.unwrap(),
        TaskOutcome::Completed(vec![7; 9]),
    );
    let name = part.file.clone();
    app.on_store(&mut context, StoreResult::ShelfWritten { name, size: 9 });
    let saved = context
        .take_commands()
        .into_iter()
        .find_map(|command| match command {
            Command::Store(StoreRequest::Save { key, value }) if key == GETTING_KEY => Some(value),
            _ => None,
        })
        .expect("a record of it");

    let (mut context, mut app) = started(CLARA_BW_METRICS);
    app.on_store(
        &mut context,
        StoreResult::Loaded {
            key: GETTING_KEY.into(),
            value: Some(saved),
        },
    );
    let getting = app.getting.as_ref().expect("a download");
    assert_eq!((&getting.wanted, getting.at), (&part, 9));
    let row = app.offer_entry(Offer::Fetching);
    assert!(matches!(&row.get, Get::Resume(action) if action == FETCHING));
    tap(&mut app, &mut context, FETCHING);
    assert_eq!(app.stage, Stage::Found);
    let task = open(&app).asked.files.unwrap();
    app.on_task(&mut context, task, TaskOutcome::Failed(TaskError::Offline));
    assert_eq!(app.found_says(&app.parts()).as_deref(), Some("Resume"));
    tap(&mut app, &mut context, GET);
    assert!(app.getting.as_ref().unwrap().is_running());
    app.on_action(&mut context, ActionId::BACK);
    assert_eq!(app.stage, Stage::Library);
}

#[test]
fn a_page_says_which_download_it_would_take_the_place_of() {
    let (mut context, mut app) = started(CLARA_BW_METRICS);
    app.on_store(
        &mut context,
        StoreResult::Loaded {
            key: GETTING_KEY.into(),
            value: Some(format!("{}\t{}", CLASSICS[1].file, 40 << 20).into_bytes()),
        },
    );
    assert_eq!(
        app.said_of(CLASSICS[0].file).map(|said| said.words),
        Some("This takes the place of A Christmas Carol, which is 52% downloaded.".into())
    );
    assert!(app
        .said_of(CLASSICS[1].file)
        .is_some_and(|said| said.done.is_some()));
}

#[test]
fn looking_into_one_book_after_another_neither_stops_a_download_nor_is_an_error() {
    let (mut context, mut app) = searched(CLARA_BW_METRICS, FOUND);
    app.getting = None;
    app.on_store(
        &mut context,
        StoreResult::Loaded {
            key: GETTING_KEY.into(),
            value: Some(format!("{}\t9", CLASSICS[1].file).into_bytes()),
        },
    );
    for _ in 0..3 {
        tap(&mut app, &mut context, &hit_action(2));
        app.on_action(&mut context, ActionId::BACK);
    }
    assert!(no_place(&context), "the test asked for too little");
    tap(&mut app, &mut context, &hit_action(2));
    let said = app.found_said(&app.parts()).expect("a line").words;
    assert_eq!(said, "Looking for the file.");
    app.get(&mut context, Wanted::classic(1));
    assert!(app.getting.as_ref().unwrap().is_running());

    // One that was let go of ends, and there is room again.
    let (mut context, _) = started(CLARA_BW_METRICS);
    app.on_task(&mut context, TaskId(900), TaskOutcome::Cancelled);
    assert!(app.getting.as_ref().unwrap().task().is_some());
    assert!(open(&app).asked.files.is_some());
}

#[test]
fn the_name_a_book_has_on_the_shelf_is_one_a_shelf_takes() {
    let long = "The Strange Case of Dr Jekyll and Mr Hyde and Other Tales of Terror";
    for (title, part) in [
        (long, (12, 12)),
        ("孫子兵法", (1, 1)),
        (
            "Honorificabilitudinitatibushonorificabilitudinitatibus",
            (1, 9),
        ),
    ] {
        let file = shelf_file(title, part, "an_item/a file.m4b");
        assert!(kobo_sdk::is_valid_key(&file), "{file}");
        assert!(classics::is_fetched(&file), "{file}");
        // Another recording of it is another file.
        assert_ne!(file, shelf_file(title, part, "another/a file.m4b"));
    }
}

#[test]
fn a_cover_and_a_reader_that_come_apart_cost_one_drawing_and_not_two() {
    let (mut context, mut app) = searched(CLARA_BW_METRICS, FOUND);
    tap(&mut app, &mut context, &hit_action(2));
    let task = open(&app).asked.files;
    answer(&mut app, &mut context, task, WHOLE);
    let _ = context.take_commands();
    let drawn = |context: &mut Context| {
        let commands = context.take_commands();
        let put = |command: &&Command| matches!(command, Command::PutPicture { .. });
        commands.iter().filter(put).count()
    };
    let task = open(&app).asked.about;
    answer(
        &mut app,
        &mut context,
        task,
        r#"{"result":"Read by Cori Samuel."}"#,
    );
    assert_eq!(drawn(&mut context), 0);
    let grey: Vec<u8> = (0..200_u32 * 200).map(|nth| (nth % 251) as u8).collect();
    let cover = kobo_image::encode_png_grey(200, 200, &grey).unwrap();
    let task = open(&app).asked.cover.expect("a cover");
    app.on_task(&mut context, task, TaskOutcome::Completed(cover));
    assert_eq!(drawn(&mut context), 1);
    assert!(open(&app).cover.is_some());
    // The library has it from when the book is asked for.
    tap(&mut app, &mut context, GET);
    let id = shelf_id(&app.parts()[0].file);
    assert!(app.shelf.art.contains_key(&id));
    tap(&mut app, &mut context, STOP);
    assert!(app.shelf.art.contains_key(&id));
    tap(&mut app, &mut context, "remove-download");
    tap(&mut app, &mut context, "discard-download");
    assert!(!app.shelf.art.contains_key(&id));
}

#[test]
fn the_pages_laid_out_for_large_text_fit_and_turn() {
    for scale in [CLARA_BW_METRICS.text_scale, kobo_sdk::TextScale::Largest] {
        let mut metrics = CLARA_BW_METRICS;
        metrics.text_scale = scale;
        let (mut context, mut app) = searched(metrics, FOUND);
        app.shelf.drawn_in_tests = false;
        let fits = |app: &Audiobook, context: &Context| {
            let issues = app.adding_screen(context).validate(&metrics);
            assert!(issues.is_empty(), "{:?} {scale:?}: {issues:?}", app.stage);
        };
        fits(&app, &context);
        tap(&mut app, &mut context, &hit_action(0));
        fits(&app, &context);
        let task = open(&app).asked.files;
        answer(&mut app, &mut context, task, PARTS);
        fits(&app, &context);
        app.on_action(&mut context, ActionId::BACK);
        app.on_action(&mut context, ActionId::BACK);
        assert_eq!(app.stage, Stage::Add);
        for _ in 0..app.pages_here(&context) {
            fits(&app, &context);
            tap(&mut app, &mut context, NEXT);
        }
    }
}
