//! The app end to end, against a store and a shelf held in memory.

use super::*;
use kobo_inbox::Sent;
use kobo_sdk::{
    Chrome, DiagnosticSeverity, DisplayMetrics, Screen, StoreError, StoreRequest, TextScale,
    CLARA_BW_METRICS,
};
use std::collections::{BTreeMap, VecDeque};

const SMALL_PANEL: DisplayMetrics = DisplayMetrics {
    width: 758,
    height: 1024,
    pixels_per_inch: 212,
    ..CLARA_BW_METRICS
};

/// What the reader keeps between one run of the app and the next.
#[derive(Clone, Default)]
struct Kept {
    store: BTreeMap<String, Vec<u8>>,
    shelf: BTreeMap<String, Vec<u8>>,
    /// Refuses every write while set, as a full reader does.
    full: bool,
}

struct Bench {
    runner: AppRunner<App>,
    kept: Kept,
    screen: Option<Screen>,
    metrics: DisplayMetrics,
    /// Whether the screen was last asked to stay on.
    awake: bool,
    tasks: Vec<TaskId>,
}

impl Bench {
    fn open(kept: Kept, metrics: DisplayMetrics) -> Self {
        let mut bench = Self {
            runner: AppRunner::with_metrics(App::default(), metrics),
            kept,
            screen: None,
            metrics,
            awake: false,
            tasks: Vec::new(),
        };
        let commands = bench.runner.start();
        bench.serve(commands);
        bench
    }

    fn fresh() -> Self {
        Self::open(Kept::default(), CLARA_BW_METRICS)
    }

    /// Answers everything the app asks for until it asks for nothing.
    fn serve(&mut self, commands: Vec<Command>) {
        let mut waiting: VecDeque<Command> = commands.into();
        while let Some(command) = waiting.pop_front() {
            match command {
                Command::SetScreen(screen) => self.screen = Some(screen),
                Command::Store(request) => {
                    let result = self.answer(request);
                    waiting.extend(self.runner.store_result(result));
                }
                Command::Device(DeviceRequest::KeepAwake { .. }) => self.awake = true,
                Command::Device(DeviceRequest::AllowSleep) => self.awake = false,
                Command::Spawn { task, .. } => self.tasks.push(task),
                _ => {}
            }
        }
    }

    fn answer(&mut self, request: StoreRequest) -> StoreResult {
        match request {
            StoreRequest::Save { .. } | StoreRequest::ShelfWrite { .. } if self.kept.full => {
                StoreResult::Denied(StoreError::NoRoom)
            }
            StoreRequest::Save { key, value } => {
                self.kept.store.insert(key.clone(), value);
                StoreResult::Saved { key }
            }
            StoreRequest::Load { key } => StoreResult::Loaded {
                value: self.kept.store.get(&key).cloned(),
                key,
            },
            StoreRequest::ShelfWrite {
                name,
                offset,
                bytes,
                ..
            } => {
                let file = self.kept.shelf.entry(name.clone()).or_default();
                file.truncate(usize::try_from(offset).expect("offset"));
                file.extend(bytes);
                StoreResult::ShelfWritten {
                    name,
                    size: u32::try_from(file.len()).expect("size"),
                }
            }
            StoreRequest::ShelfRead {
                name,
                offset,
                length,
            } => {
                let Some(file) = self.kept.shelf.get(&name) else {
                    return StoreResult::Denied(StoreError::Missing);
                };
                let from = usize::try_from(offset).expect("offset").min(file.len());
                let to = (from + usize::try_from(length).expect("length")).min(file.len());
                StoreResult::ShelfRead {
                    name,
                    offset,
                    bytes: file[from..to].to_vec(),
                    size: u32::try_from(file.len()).expect("size"),
                }
            }
            StoreRequest::ShelfRemove { name } => {
                self.kept.shelf.remove(&name);
                StoreResult::ShelfRemoved { name }
            }
            other => panic!("the app has no use for {other:?}"),
        }
    }

    fn tap(&mut self, name: &str) {
        self.act(action_id(name));
    }

    fn act(&mut self, action: ActionId) {
        let commands = self.runner.action(action);
        self.serve(commands);
    }

    fn back(&mut self) {
        self.act(ActionId::BACK);
    }

    /// Everything on the screen, as text to look for words in.
    fn drawn(&self) -> String {
        // A command is sent with hyphens that do not break.
        format!("{:?}", self.screen)
            .replace("\\u{2011}", "-")
            .replace('\u{2011}', "-")
    }

    fn says(&self, words: &str) -> bool {
        self.drawn().contains(words)
    }

    /// Opens a recipe in the list by its name.
    fn open_recipe(&mut self, title: &str) {
        let at = self
            .runner
            .app()
            .recipes
            .iter()
            .position(|recipe| recipe.title == title)
            .expect("the recipe is in the box");
        self.tap(&format!("recipe-{at}"));
    }

    #[track_caller]
    fn assert_fits(&self) {
        let screen = self.screen.as_ref().expect("a screen");
        let chrome = Chrome::for_screen(screen, false, Chrome::measuring(true).status);
        let errors: Vec<_> = screen
            .diagnostics(&self.metrics, &chrome)
            .issues
            .into_iter()
            .filter(|issue| issue.severity == DiagnosticSeverity::Error)
            .collect();
        assert!(errors.is_empty(), "{:?}: {errors:#?}", self.metrics);
    }

    fn sent_files(&self) -> usize {
        self.kept
            .shelf
            .keys()
            .filter(|name| name.starts_with("sent-"))
            .count()
    }
}

/// Puts a file on the shelf the way `kobo send` does.
fn send(kept: &mut Kept, title: &str, kind: &str, digit: char, bytes: &[u8]) {
    let sha256 = digit.to_string().repeat(64);
    let file = kobo_inbox::file_name(&sha256, kind);
    let mut list = kept
        .shelf
        .get(kobo_inbox::MANIFEST)
        .and_then(|bytes| kobo_inbox::decode(bytes).ok())
        .unwrap_or_default();
    list.push(Sent {
        file: file.clone(),
        title: title.to_owned(),
        kind: kind.to_owned(),
        bytes: u64::try_from(bytes.len()).expect("size"),
        sha256,
    });
    kept.shelf
        .insert(kobo_inbox::MANIFEST.to_owned(), kobo_inbox::encode(&list));
    kept.shelf.insert(file, bytes.to_vec());
}

/// A recipe with everything a recipe can have, and a step too long for one
/// page.
fn long() -> String {
    let long =
        "Stir the pot slowly and scrape the bottom of it well with a wooden spoon. ".repeat(5);
    format!(
        ">> servings: 4\n>> cook time: 2 hours\n>> source: A notebook kept in the kitchen\n\
         >> tags: Supper\n\n= Stew =\n\nBrown @beef{{500%g}}(cut in cubes), @onions{{2}} and \
         @carrots{{3}} in @oil{{2%tbsp}}.\n\nCook for ~{{2%hours}}. {long}\n\n= Dumplings =\n\n\
         Mix @flour{{100%g}} and @suet{{50%g}}.\n\n> Better the next day. {long}\n"
    )
}

#[test]
fn a_first_run_has_recipes_to_cook_before_anything_is_sent() {
    let mut bench = Bench::fresh();
    for title in [
        "Indian Pudding",
        "Soft Molasses Gingerbread",
        "Split Pea Soup",
    ] {
        assert!(bench.says(title));
    }
    bench.assert_fits();
    bench.open_recipe("Split Pea Soup");
    assert!(bench.says("Fannie Merritt Farmer"));
    assert!(bench.says("1 cup dried split peas"));
    bench.tap("cook");
    assert!(bench.says("Step 1 of 5"));
    assert!(bench.awake);
    bench.tap("page-next");
    assert!(bench.says("Simmer three or four hours"));
    assert!(bench.says("Start 3 h timer"));
    bench.back();
    assert!(!bench.awake);
    assert!(bench.says("Go on cooking"));
}

#[test]
fn every_screen_fits_every_supported_panel_at_every_text_size() {
    let mut kept = Kept::default();
    send(&mut kept, "Beef stew", "cook", 'a', long().as_bytes());
    for panel in [CLARA_BW_METRICS, SMALL_PANEL] {
        for text_scale in TextScale::STEPS {
            let metrics = DisplayMetrics {
                text_scale,
                ..panel
            };
            let mut bench = Bench::open(kept.clone(), metrics);
            assert!(bench.says("Added 1 recipe."));
            bench.assert_fits();
            for beside in ["add", "categories", "search"] {
                bench.tap(beside);
                bench.assert_fits();
                bench.tap("page-next");
                bench.assert_fits();
                if beside == "search" {
                    let commands = bench.runner.cancel_text();
                    bench.serve(commands);
                } else {
                    bench.back();
                }
            }
            bench.open_recipe("Beef stew");
            let mut read = String::new();
            let pages = bench.runner.app().folds.pages();
            for _ in 0..pages {
                bench.assert_fits();
                read.push_str(&bench.drawn());
                bench.tap("page-next");
            }
            for words in [
                "500 g beef, cut in cubes",
                "Dumplings",
                "Better the next day",
            ] {
                assert!(read.contains(words), "{words} at {metrics:?}");
            }
            bench.tap("cook");
            for _ in 0..12 {
                bench.assert_fits();
                bench.tap("start-timer");
                bench.assert_fits();
                bench.tap("page-next");
            }
            assert!(bench.says("Step 3 of 3"));
            bench.tap("ingredients");
            bench.assert_fits();
            bench.tap("tick-1");
            bench.assert_fits();
        }
    }
}

#[test]
fn the_step_the_amounts_and_the_ticks_survive_a_restart() {
    let mut bench = Bench::fresh();
    bench.open_recipe("Indian Pudding");
    // Three times, since the book does not say how many it serves.
    bench.tap("servings");
    assert!(bench.says("3×"));
    bench.tap("scale-4");
    assert!(bench.says("15 cups scalded milk"));
    bench.tap("cook");
    bench.tap("page-next");
    bench.tap("ingredients");
    assert!(bench.says("1½ cups molasses"));
    bench.tap("tick-2");
    let again = Bench::open(bench.kept.clone(), CLARA_BW_METRICS);
    assert!(again.says("1½ cups molasses"), "it did not reopen there");
    let cooking = again.runner.app().place.cooking.clone().expect("a recipe");
    assert_eq!(cooking.step, 1);
    assert!(cooking.ticked.contains(&2));
    assert!(again.awake);
}

#[test]
fn finishing_takes_the_recipe_off_the_stove_and_keeps_it_in_the_box() {
    let mut bench = Bench::fresh();
    bench.open_recipe("Indian Pudding");
    bench.tap("cook");
    bench.back();
    bench.back();
    assert!(bench.says("Step 1 of 5"));
    bench.tap("resume");
    for _ in 0..4 {
        bench.tap("page-next");
    }
    bench.tap("finish");
    assert!(!bench.says("Step 5 of 5") && !bench.awake);
    assert!(bench.runner.app().place.cooking.is_none());
    assert!(bench.says("Indian Pudding"));
}

#[test]
fn a_timer_redraws_as_it_runs_and_can_be_stopped() {
    let mut bench = Bench::fresh();
    bench.open_recipe("Soft Molasses Gingerbread");
    bench.tap("cook");
    for _ in 0..3 {
        bench.tap("page-next");
    }
    bench.tap("start-timer");
    assert!(bench.says("Timer from step 4: 15 min left"));
    let task = bench.tasks.pop().expect("a tick");
    let commands = bench
        .runner
        .task_outcome(task, TaskOutcome::Completed(Vec::new()));
    bench.serve(commands);
    assert_eq!(bench.tasks.len(), 1, "it asked for the next minute");
    bench.tap("stop-timer");
    assert!(bench.says("Start 15 min timer"));
}

#[test]
fn sent_recipes_of_every_kind_are_added_and_their_files_go() {
    let mut kept = Kept::default();
    let paprika = |name: &str| {
        paprika::squeezed(&format!(
            r#"{{"name":"{name}","source":"A friend","ingredients":"1 egg","directions":"Boil."}}"#
        ))
    };
    let archive = kobo_doc::zip::stored(&[
        ("One.paprikarecipe".to_owned(), paprika("Boiled egg")),
        ("Two.paprikarecipe".to_owned(), paprika("Another egg")),
        ("Bad.paprikarecipe".to_owned(), b"not one".to_vec()),
        ("leek_soup.cook".to_owned(), b"Boil @leeks{3}.".to_vec()),
        ("photo.jpg".to_owned(), vec![0; 40]),
    ])
    .expect("an archive");
    send(&mut kept, "Export", "zip", 'a', &archive);
    send(&mut kept, "Rice", "cook", 'b', b"Boil @rice{1%cup}.");
    let page = br#"<script type="application/ld+json">{"@type":"Recipe","name":"Toast",
"recipeIngredient":["1 slice bread"],"recipeInstructions":"Toast it."}</script>"#;
    send(&mut kept, "page", "html", 'c', page);
    send(
        &mut kept,
        "Opening hours",
        "html",
        'd',
        b"<p>Open daily</p>",
    );
    let mut bench = Bench::open(kept, CLARA_BW_METRICS);
    assert!(bench.says("Added 5 recipes."));
    assert!(bench.says("1 file in Export could not be read."));
    assert!(bench.says("Opening hours has no recipe data in it."));
    assert_eq!(bench.runner.app().recipes.len(), 8);
    assert_eq!(bench.sent_files(), 0);
    bench.assert_fits();
    bench.open_recipe("Leek soup");
    // Read back from what was kept, they are all there.
    let again = Bench::open(bench.kept.clone(), CLARA_BW_METRICS);
    assert_eq!(again.runner.app().recipes.len(), 8);
    assert!(again.says("3 leeks"));
}

#[test]
fn a_reader_with_no_room_keeps_the_sent_file_and_says_so() {
    let mut kept = Bench::fresh().kept;
    send(&mut kept, "Rice", "cook", 'b', b"Boil @rice{1%cup}.");
    kept.full = true;
    let mut bench = Bench::open(kept, CLARA_BW_METRICS);
    assert!(bench.says("could not be saved"));
    assert_eq!(bench.sent_files(), 1);
    bench.assert_fits();
    // With room again, the same tap saves it and the file goes.
    bench.kept.full = false;
    bench.tap("save-again");
    assert_eq!(bench.sent_files(), 0);
    let again = Bench::open(bench.kept.clone(), CLARA_BW_METRICS);
    assert_eq!(again.runner.app().recipes.len(), 4);
}

#[test]
fn a_recipe_sent_again_keeps_its_place_on_the_stove() {
    let mut kept = Kept::default();
    send(
        &mut kept,
        "Rice",
        "cook",
        'b',
        b"Boil @rice{1%cup}.\n\nDrain.",
    );
    let mut bench = Bench::open(kept, CLARA_BW_METRICS);
    bench.open_recipe("Rice");
    bench.tap("cook");
    bench.tap("page-next");
    let mut kept = bench.kept.clone();
    send(&mut kept, "Rice", "cook", 'e', b"Boil @rice{2%cups}.");
    let bench = Bench::open(kept, CLARA_BW_METRICS);
    assert_eq!(bench.runner.app().recipes.len(), 4);
    // The new copy is one step shorter than the place that was kept.
    assert!(bench.says("Step 1 of 1"));
}

#[test]
fn a_removed_recipe_can_be_put_back() {
    let mut bench = Bench::fresh();
    bench.open_recipe("Split Pea Soup");
    bench.tap("more");
    bench.assert_fits();
    bench.tap("remove");
    assert!(bench.says("Removed Split Pea Soup."));
    assert_eq!(bench.runner.app().recipes.len(), 2);
    bench.assert_fits();
    bench.tap("put-back");
    assert_eq!(bench.runner.app().recipes.len(), 3);
    let again = Bench::open(bench.kept.clone(), CLARA_BW_METRICS);
    assert!(again.says("Split Pea Soup"));
}

#[test]
fn a_box_emptied_by_hand_stays_empty_and_says_how_to_fill_it() {
    let mut bench = Bench::fresh();
    for title in [
        "Split Pea Soup",
        "Indian Pudding",
        "Soft Molasses Gingerbread",
    ] {
        bench.open_recipe(title);
        bench.tap("more");
        bench.tap("remove");
    }
    let again = Bench::open(bench.kept.clone(), CLARA_BW_METRICS);
    assert!(again.says("No recipes"));
    assert!(again.says("kobo send FILE --to recipebox"));
    again.assert_fits();
}

#[test]
fn a_search_finds_ingredients_and_back_shows_everything_again() {
    let mut bench = Bench::fresh();
    bench.tap("search");
    let commands = bench.runner.type_text("Ginger milk");
    bench.serve(commands);
    assert!(bench.says("Indian Pudding") && bench.says("Soft Molasses Gingerbread"));
    assert!(!bench.says("Split Pea Soup"));
    bench.back();
    assert!(bench.says("Split Pea Soup"));
    bench.tap("categories");
    bench.tap("category-2");
    assert!(bench.says("Split Pea Soup") && !bench.says("Indian Pudding"));
}

#[test]
fn a_long_list_is_cut_into_pages_that_miss_nothing_out() {
    let mut kept = Kept::default();
    let archive: Vec<(String, Vec<u8>)> = (0..90)
        .map(|number| (format!("dish {number:02}.cook"), b"Boil @rice{}.".to_vec()))
        .collect();
    let archive = kobo_doc::zip::stored(&archive).expect("an archive");
    send(&mut kept, "Dishes", "zip", 'a', &archive);
    let mut bench = Bench::open(kept, SMALL_PANEL);
    let pages = bench.runner.app().folds.pages();
    assert!(pages > 3);
    let mut read = String::new();
    for _ in 0..pages {
        bench.assert_fits();
        read.push_str(&bench.drawn());
        bench.tap("page-next");
    }
    for number in 0..90 {
        assert!(read.contains(&format!("Dish {number:02}")), "{number}");
    }
    assert!(read.contains("Split Pea Soup"));
}

#[test]
fn a_damaged_box_is_said_to_be_damaged() {
    let mut kept = Bench::fresh().kept;
    for bytes in kept.shelf.values_mut() {
        bytes.truncate(40);
    }
    let bench = Bench::open(kept, CLARA_BW_METRICS);
    assert!(bench.says("Your recipes were damaged"));
    bench.assert_fits();
}

/// "2-inch cube" is a size, so twice the soup leaves the line alone, and a
/// line left alone among changed ones has to say so.
#[test]
fn an_ingredient_that_could_not_be_scaled_says_it_is_as_written() {
    let mut bench = Bench::fresh();
    bench.open_recipe("Split Pea Soup");
    assert!(!bench.says("as written"));
    bench.tap("servings");
    bench.tap("scale-3");
    assert!(bench.says("2 cups dried split peas"));
    assert!(!bench.says("2 cups dried split peas (as written)"));
    assert!(bench.says("cube fat salt pork (as written)"));
}
